//! `DeviceBackend` adapter for Joy-Con 2 controllers reached over Bluetooth LE.
//!
//! All the protocol work lives in `flexinput-joycon2`; this file is the seam
//! that turns its `PadSnapshot`s into FlexInput `Signal`s and gives each half a
//! device id. The hub runs on its own thread, so `poll` and `enumerate` here
//! only ever touch an in-memory snapshot and never block on Bluetooth.

use std::time::{Duration, Instant};

use flexinput_core::automap::PitchScale;
use flexinput_core::Signal;
use flexinput_joycon2::rumble::{Band, Rumble};
use flexinput_joycon2::{Joycon2DongleHub, Joycon2Hub, Joycon2UsbHub, PadKey, PadState, Side};

use crate::gyro::{ACCEL_REF_G, GYRO_REF_DPS};
use crate::spike::SpikeFilter;
use crate::{layouts, ControllerKind, DeviceBackend, PhysicalDevice};

/// Accelerometer scale, now measured from hardware rather than assumed: the
/// at-rest gravity vector has magnitude ≈4096 LSB, so 1 g = 4096 LSB.
///
/// That works out to the same number as the `8.0 / 32767.0` guessed from the
/// Switch Pro, because ±8 g across 4096 LSB/g fills the full i16 range — the
/// sensor really is ±8 g over 16 bits. The scale was never the problem; the
/// field OFFSET was. Expressed via the measured constant so it stays anchored
/// to evidence instead of a coincidence.
const JC2_ACCEL_G_PER_LSB: f32 = 1.0 / flexinput_joycon2::reports::ACCEL_LSB_PER_G;

/// Optical-sensor pin units per sensor count per 60 Hz frame. The Virtual
/// KB/M multiplies its `mouse` pins by Mouse speed (default 100) into pixels
/// per 60 Hz frame, so 1/100 makes a direct wire one pixel per count by default.
const MOUSE_PIN_PER_COUNT: f32 = 1.0 / 100.0;

pub struct Joycon2Backend {
    hub: Joycon2Hub,
    usb: Joycon2UsbHub,
    dongle: Joycon2DongleHub,
    /// Per-device outlier spike filter over the six IMU axes, keyed by device
    /// id. Kept on the backend rather than on a pad because `all_pads()` hands
    /// out `PadState` BY VALUE each poll — there is no per-pad struct here that
    /// lives across polls to hang it on. Entries are pruned in `enumerate`.
    spike: std::collections::HashMap<String, SpikeFilter>,
    /// Each half's rumble pins as last sent, keyed by device id; handed to the
    /// transports once per output pass (`end_output_pass`).
    rumble: std::collections::HashMap<String, RumbleOut>,
}

/// How often a rumble that keeps playing unchanged is handed over again, so a
/// half that reconnects mid-rumble picks it back up.
const RUMBLE_REFRESH: Duration = Duration::from_millis(250);

/// The rumble pins of one half, as last sent.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct RumblePins {
    hd_amp: f32,
    hd_freq: f32,
    hd2_amp: f32,
    hd2_freq: f32,
    strong: f32,
    weak: f32,
}

impl RumblePins {
    /// Take one pin's value; `false` for a pin that is not rumble.
    fn set(&mut self, pin: &str, v: f32) -> bool {
        let v = if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        };
        match pin {
            "hd_l_amp" => self.hd_amp = v,
            "hd_l_freq" => self.hd_freq = v,
            "hd2_l_amp" => self.hd2_amp = v,
            "hd2_l_freq" => self.hd2_freq = v,
            "rumble_strong" => self.strong = v,
            "rumble_weak" => self.weak = v,
            _ => return false,
        }
        true
    }

    /// What the half plays. HD wins whenever either carrier sounds, as on the
    /// Switch Pro, so the two paths never fight: carrier 1 on the low band,
    /// carrier 2 on the high band, each at its pin's pitch. Otherwise the
    /// classic motors, the way SDL plays them on these pads.
    fn rumble(&self) -> Rumble {
        if self.hd_amp > 0.0 || self.hd2_amp > 0.0 {
            let scale = jc2_pitch_scale();
            Rumble {
                low: Band {
                    hz: scale.hz(self.hd_freq),
                    amp: self.hd_amp,
                },
                high: Band {
                    hz: scale.hz(self.hd2_freq),
                    amp: self.hd2_amp,
                },
            }
        } else {
            Rumble::classic(self.strong, self.weak)
        }
    }
}

/// The scale a Joy-Con 2 reads its `hd*_freq` pins on — the engine's own
/// answer for this layout, so a pitch the engine converts for the pad and the
/// pitch the encoder plays can never disagree.
fn jc2_pitch_scale() -> PitchScale {
    static SCALE: std::sync::OnceLock<PitchScale> = std::sync::OnceLock::new();
    *SCALE.get_or_init(|| {
        let pins: Vec<String> = layouts::inputs_for(ControllerKind::JoyCon2L)
            .into_iter()
            .map(|p| p.id)
            .collect();
        PitchScale::of_pin("hd_l_freq", pins.iter().map(String::as_str))
            .unwrap_or(PitchScale::DualSense)
    })
}

#[derive(Debug, Default)]
struct RumbleOut {
    pins: RumblePins,
    pushed: Option<Rumble>,
    pushed_at: Option<Instant>,
}

impl Joycon2Backend {
    /// Pads from every transport, best first.
    ///
    /// A controller reachable over both would appear twice, but the two get
    /// different `PadKey` addresses (USB synthesises one, tagged `0xFE`/`0xFF`
    /// so it can never collide with a real BD_ADDR) and therefore different
    /// device ids, so nothing is silently overwritten — the user just sees two
    /// entries and can wire the one they want.
    fn all_pads(&self) -> Vec<PadState> {
        // Dongle first: it is the only transport that holds a link
        // indefinitely, so when a controller is reachable both ways its dongle
        // entry is the one a user should reach for.
        let mut pads = self.dongle.pads();
        pads.extend(self.usb.pads());
        pads.extend(self.hub.pads());
        pads
    }
}

impl Joycon2Backend {
    /// Start the transports. Both Bluetooth ones run Nintendo's pairing
    /// handshake on a controller's first connect each run, so it wakes and
    /// reconnects on a button press — see `flexinput_joycon2::pairing`.
    pub fn new() -> Self {
        // Dongle FIRST, so its readiness flag exists before the hub can scan.
        // Constructing the hub first leaves a window in which the Windows stack
        // scans, spots a remembered controller and auto-connects it — after
        // which the dongle cannot see the pad at all.
        let dongle = Joycon2DongleHub::new();
        // ❗ The flag goes in at construction. Handing it over afterwards left
        // a window in which this hub scanned with no flag set, which Windows
        // used to claim a remembered controller before the dongle was ready —
        // see `Joycon2Hub::start`.
        let hub = Joycon2Hub::start(Some(dongle.state_flag()));
        Self {
            hub,
            // Started unconditionally: it costs one idle thread polling hidapi
            // every 2 s, and a wired controller is strictly better than a
            // Bluetooth one here — Windows reclaims unpaired BLE links every
            // ~30 s and nothing we can do from a GATT client prevents it.
            usb: Joycon2UsbHub::new(),
            dongle,
            spike: std::collections::HashMap::new(),
            rumble: std::collections::HashMap::new(),
        }
    }
}

/// Where the gyro pins get their angular rate.
///
/// ⭐ **Roll and pitch come from the fields; only yaw does not.** That split is
/// the whole point, and it was arrived at the hard way — by replacing all three
/// at once and making two working axes worse.
///
/// The fields are the controller's own integrated motion, differenced back into
/// a rate. Being integrated rather than differentiated, they are QUIET: about
/// 1 °/s of noise at rest. Roll and pitch worked well on hardware from that
/// source and there was never a reason to touch them.
///
/// ❗ Yaw was the broken one, and for a reason no gain or axis map can reach:
/// the field that carries it responds to more than yaw, so a tilted controller
/// bled roll into it. What fixes that is not a different field but a
/// PROJECTION — the component of the body rate about gravity, `omega . g_hat`,
/// which is yaw by definition however the pad is held.
///
/// ⛔ And explicitly NOT by differentiating the accelerometer. The orientation
/// estimate's roll and pitch rates do exactly that, and it multiplies the
/// accelerometer's noise by the report rate: 13–26 °/s of jitter while sitting
/// perfectly still, against the fields' ~1. Smoothing it enough to matter costs
/// more lag than aiming can afford. [`GyroSource::Orientation`] keeps that path
/// available for comparison; it should not be the default and was a mistake as
/// one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GyroSource {
    /// Roll and pitch from the fields, yaw about gravity. The default.
    Hybrid,
    /// All three straight from the fields — yaw included, contamination and
    /// all. `FLEXINPUT_JC2_GYRO_SOURCE=field`.
    Field,
    /// All three from the orientation estimate: axis-isolated, and noisy with
    /// it. `FLEXINPUT_JC2_GYRO_SOURCE=orientation`.
    Orientation,
}

fn gyro_source() -> GyroSource {
    static SRC: std::sync::OnceLock<GyroSource> = std::sync::OnceLock::new();
    *SRC.get_or_init(|| {
        let Ok(raw) = std::env::var("FLEXINPUT_JC2_GYRO_SOURCE") else {
            return GyroSource::Hybrid;
        };
        let src = match raw.trim().to_ascii_lowercase().as_str() {
            "field" => GyroSource::Field,
            "orientation" => GyroSource::Orientation,
            "hybrid" => GyroSource::Hybrid,
            other => {
                eprintln!(
                    "[jc2] FLEXINPUT_JC2_GYRO_SOURCE={other:?} is not \
                     hybrid/field/orientation — ignoring"
                );
                GyroSource::Hybrid
            }
        };
        if src != GyroSource::Hybrid {
            eprintln!("[jc2] gyro pin source overridden: {raw}");
        }
        src
    })
}

/// Undo the pin gain, taking a drift measured on the field rate back into the
/// space the decoder subtracts it in.
///
/// Trivial arithmetic with an untrivial failure mode: get it backwards and the
/// correction is applied at `gain²`, which on the yaw field is sixteen times
/// the measured value, pointed the wrong way. It reads as "calibration made the
/// drift much worse", which is not an obvious symptom of a division.
fn pre_gain_drift(post_gain: [f32; 3], gain: [f32; 3]) -> [f32; 3] {
    [
        post_gain[0] / gain[0],
        post_gain[1] / gain[1],
        post_gain[2] / gain[2],
    ]
}

/// Device id for one half.
///
/// The BLE address is folded in because two same-side halves can be connected
/// at once (two left Joy-Cons for two players), and an index would shuffle
/// between sessions and silently repoint a user's saved wiring at the other
/// controller. The address is stable for the life of the hardware.
fn device_id(key: &PadKey) -> String {
    format!(
        "jc2:{}:{}",
        kind_for(key.side).id_slug(),
        key.address_slug()
    )
}

fn kind_for(side: Side) -> ControllerKind {
    match side {
        Side::Left => ControllerKind::JoyCon2L,
        Side::Right => ControllerKind::JoyCon2R,
    }
}

/// Map raw IMU counts into FlexInput's canonical frame: gyro `(roll, pitch,
/// yaw)`, accel `(forward, side, vertical)`.
///
/// This mirrors the Switch Pro parser in `gyro.rs`, which is the canonical
/// reference — accel passes straight through and gyro Y/Z are negated. That is
/// the right starting point because both are Nintendo IMUs, but a detached
/// Joy-Con is held rotated 90° from a Pro Controller, so the axes almost
/// certainly need a per-orientation rotation on top. Left deliberately
/// un-rotated until it can be checked against real hardware rather than
/// guessed — a wrong rotation here is much harder to spot than none.
///
/// ❗ `gyro` now arrives already in **degrees per second**, from
/// [`flexinput_joycon2::reports::OrientationTracker`], so the only conversion
/// left is into the shared normalised unit. It used to arrive as angle counts
/// per report from differencing three fields, two of which are not angles.
///
/// The Y/Z negation is unchanged and still unverified — it is a convention
/// question, and a per-device baseline in calibration cancels a fixed frame
/// offset either way.
fn canonical_imu(accel: [i32; 3], gyro_dps: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let gs = 1.0 / GYRO_REF_DPS;
    let as_ = JC2_ACCEL_G_PER_LSB / ACCEL_REF_G;
    let a = flexinput_joycon2::reports::to_canonical_accel(accel);
    (
        // ❗ NO per-axis negation here any more. It was inherited from the
        // Switch Pro parser, which signs RAW SENSOR axes; these rates are not
        // raw sensor output — they are differences of angles already computed
        // in the canonical frame, so negating them again mirrors two axes.
        [gyro_dps[0] * gs, gyro_dps[1] * gs, gyro_dps[2] * gs],
        [a[0] as f32 * as_, a[1] as f32 * as_, a[2] as f32 * as_],
    )
}

/// Build an absolute orientation quaternion: gravity for roll and pitch, the
/// heading field for yaw.
///
/// ⭐ **This used to compose three `Motion::angle` fields as Euler angles, and
/// that is why the 3D model tumbled** — spinning through several revolutions on
/// a small turn, with the calibration baseline unable to help. Only one of those
/// three fields is an angle. The other two were exhaustively disproven (see
/// [`flexinput_joycon2::reports::Motion::angle`]), so no composition order,
/// handedness or per-axis scale could ever have made them work: the inputs were
/// wrong, not the arithmetic.
///
/// What replaces them needs no reverse engineering at all:
///
/// * **roll and pitch from gravity.** The accelerometer is the best-established
///   thing on this controller — 4096 LSB/g, confirmed by measurement and then
///   independently by the device's own scale block.
/// * **yaw from the heading field**, which is absolute and magnetometer-
///   corrected: ≤4.5° drift across a full 360° turn.
///
/// So the composition is no longer a guess either. Roll and pitch are defined
/// as rotations that bring the measured gravity vector back to vertical, and
/// yaw is applied about that vertical — which is exactly `Rz · Ry · Rx`.
///
/// A per-device baseline captured during calibration still cancels any fixed
/// mounting offset on top of this.
/// ⭐ **Superseded by `Joycon2Hub`'s quaternion.** Kept only for the tests that
/// pin the gravity/pitch conventions; live code takes `pad.orientation_quat`.
///
/// Rebuilding a rotation from Euler angles means re-deciding a composition
/// convention, and that has now been got wrong twice — once here and once in
/// the extraction on the other side. The transport integrates body rates into a
/// quaternion directly, so there is nothing left to reconstruct.
#[cfg_attr(not(test), allow(dead_code))]
fn canonical_orientation(euler: [f32; 3]) -> glam::Quat {
    let [roll, pitch, yaw] = euler;
    // ❗ Takes the euler the TRANSPORT already computed, rather than
    // recomputing from the raw report. Yaw needs unwrapping and unwrapping is
    // stateful: the heading field spans half a turn and wraps twice per
    // revolution, so anything recomputing it without wrap history flips 180
    // degrees at every seam. That showed up as instant full-scale jumps on an
    // otherwise noisy yaw trace.
    //
    // The rotations are INVERTED relative to the angles because this quaternion
    // must take the body frame to the world frame: pitch and yaw are stored
    // with the canonical sign convention (pitch + nose-up, yaw + clockwise),
    // and undoing a nose-up tilt is a nose-DOWN rotation. Pinned by the test
    // that rotates measured gravity onto world up.
    glam::Quat::from_rotation_z(yaw)
        * glam::Quat::from_rotation_y(-pitch)
        * glam::Quat::from_rotation_x(roll)
}

fn push_common(
    out: &mut Vec<(String, String, Signal)>,
    dev: &str,
    pad: &PadState,
    spike: &mut SpikeFilter,
) {
    // The optical sensor, in the Virtual KB/M's mouse units so a plain wire
    // works: +Y up, and scaled so the default Mouse speed (100) moves one
    // pixel per sensor count. The raw per-report step can't sit on a held pin
    // (see `MouseTracker`), so this is its velocity.
    let now = std::time::Instant::now();
    // Only while the sensor is streamed — the same switch that declares them.
    if crate::layouts::JC2_MOUSE_STREAMED {
        let [mx, my] = pad.mouse.velocity(now);
        let motion = glam::Vec2::new(mx, -my) * MOUSE_PIN_PER_COUNT;
        out.push((dev.into(), "optical_motion".into(), Signal::Vec2(motion)));
        out.push((
            dev.into(),
            "optical_contact".into(),
            Signal::Bool(pad.mouse.contact(now)),
        ));
        for (pin, v) in [
            ("optical_x", motion.x),
            ("optical_y", motion.y),
            ("optical_distance", pad.snapshot.mouse.distance as f32),
        ] {
            out.push((dev.into(), pin.into(), Signal::Float(v)));
        }
    }

    let mut f = |pin: &str, v: f32| out.push((dev.into(), pin.into(), Signal::Float(v)));
    f("battery", pad.snapshot.power.fraction());

    // ⭐ The gyro pins now carry the FIELD-derived rate, not the accel-derived
    // one.
    //
    // `pad.gyro` differentiates tilt read from the accelerometer, which is the
    // worst available rate source at exactly the moment it matters: during a
    // flick the accel measures centripetal load on top of gravity, so the tilt
    // it implies is wrong precisely when the rate is largest. Captured sweep
    // frames read 2627/649/3088 against a 4096 magnitude — the "gravity"
    // direction there is fiction.
    //
    // The field-derived rate has none of that. It is the controller's own
    // integrated motion, differenced back into a rate, and on hardware it is
    // the difference between motion controls that are unusable and ones that
    // are not. Putting it on `gyro_x/y/z` means the existing curve, filter and
    // 3DOF tooling applies to it without anyone having to wire a probe pin.
    let rate = match gyro_source() {
        GyroSource::Orientation => pad.gyro,
        GyroSource::Field => flexinput_joycon2::reports::canonical_field_rate(pad.field_rate),
        // Roll and pitch from the fields with their pose-dependent leak
        // cancelled against gravity, yaw projected about gravity — all three
        // computed in the decoder, which is the only place that has the tilt,
        // the field rates and the trust gate in one hand. See `GyroSource`.
        GyroSource::Hybrid => pad.pin_rate,
    };
    let (gyro, accel) = canonical_imu(pad.snapshot.motion.accel, rate);
    // Outlier suppression, applied to the six axes as one sample. This sits
    // AFTER `canonical_imu` on purpose: the filter's thresholds are expressed
    // in the shared normalized units every backend converges on, so it behaves
    // identically here and on the raw-HID path.
    let imu = spike.push([gyro[0], gyro[1], gyro[2], accel[0], accel[1], accel[2]]);
    f("gyro_x", imu[0]);
    f("gyro_y", imu[1]);
    f("gyro_z", imu[2]);
    f("accel_x", imu[3]);
    f("accel_y", imu[4]);
    f("accel_z", imu[5]);
    // IMU die temperature (°C), when the pad reports one — the gyro warm-up
    // tracks it. The decoder reads a zero word as absence, so pads whose
    // block carries no sensor (measured: every M12-S capture) push nothing.
    if let Some(t) = pad.snapshot.motion.temp_c {
        f("temperature", t);
    }

    // Absolute orientation. Pushed here rather than beside the accel pins
    // because `f` above holds a unique borrow of `out` for its whole scope.
    // Straight from the transport — see `canonical_orientation`.
    let qv = pad.orientation_quat;
    let q = glam::Quat::from_xyzw(qv[0], qv[1], qv[2], qv[3]).normalize();
    out.push((
        dev.into(),
        "orientation".into(),
        Signal::Vec4(glam::Vec4::new(q.x, q.y, q.z, q.w)),
    ));

    let mut bo = |pin: &str, v: bool| out.push((dev.into(), pin.into(), Signal::Bool(v)));
    bo("charging", pad.snapshot.power.charging);
    // The rail buttons are pushed per side — see `push_left` / `push_right` —
    // because which paddle slot they occupy depends on which half they are on.
}

fn push_left(out: &mut Vec<(String, String, Signal)>, dev: &str, pad: &PadState) {
    let b = pad.snapshot.buttons;
    let (x, y) = pad.stick;

    out.push((
        dev.into(),
        "left_stick".into(),
        Signal::Vec2(glam::Vec2::new(x, y)),
    ));
    out.push((dev.into(), "left_stick_x".into(), Signal::Float(x)));
    out.push((dev.into(), "left_stick_y".into(), Signal::Float(y)));

    // D-pad axes are derived from the discrete buttons, matching how the gilrs
    // backend builds them (see the note there about not using
    // axis_dpad_to_button).
    let dx = (b.dpad_right as i8 - b.dpad_left as i8) as f32;
    let dy = (b.dpad_up as i8 - b.dpad_down as i8) as f32;
    out.push((
        dev.into(),
        "dpad".into(),
        Signal::Vec2(glam::Vec2::new(dx, dy)),
    ));
    out.push((dev.into(), "dpad_x".into(), Signal::Float(dx)));
    out.push((dev.into(), "dpad_y".into(), Signal::Float(dy)));

    // Absolute orientation. Pushed here rather than beside the accel pins
    // because `f` above holds a unique borrow of `out` for its whole scope.
    // Straight from the transport — see `canonical_orientation`.
    let qv = pad.orientation_quat;
    let q = glam::Quat::from_xyzw(qv[0], qv[1], qv[2], qv[3]).normalize();
    out.push((
        dev.into(),
        "orientation".into(),
        Signal::Vec4(glam::Vec4::new(q.x, q.y, q.z, q.w)),
    ));

    let mut bo = |pin: &str, v: bool| out.push((dev.into(), pin.into(), Signal::Bool(v)));
    bo("btn_lb", b.shoulder);
    bo("btn_lt_dig", b.z);
    bo("btn_ls", b.stick);
    bo("btn_back", b.minus);
    bo("btn_capture", b.capture);
    bo("dpad_up", b.dpad_up);
    bo("dpad_down", b.dpad_down);
    bo("dpad_left", b.dpad_left);
    bo("dpad_right", b.dpad_right);
    // This half's rail buttons, under the standard paddle vocabulary.
    bo("btn_paddle_l1", b.sl);
    bo("btn_paddle_l2", b.sr);
}

fn push_right(out: &mut Vec<(String, String, Signal)>, dev: &str, pad: &PadState) {
    let b = pad.snapshot.buttons;
    let (x, y) = pad.stick;

    out.push((
        dev.into(),
        "right_stick".into(),
        Signal::Vec2(glam::Vec2::new(x, y)),
    ));
    out.push((dev.into(), "right_stick_x".into(), Signal::Float(x)));
    out.push((dev.into(), "right_stick_y".into(), Signal::Float(y)));

    // Absolute orientation. Pushed here rather than beside the accel pins
    // because `f` above holds a unique borrow of `out` for its whole scope.
    // Straight from the transport — see `canonical_orientation`.
    let qv = pad.orientation_quat;
    let q = glam::Quat::from_xyzw(qv[0], qv[1], qv[2], qv[3]).normalize();
    out.push((
        dev.into(),
        "orientation".into(),
        Signal::Vec4(glam::Vec4::new(q.x, q.y, q.z, q.w)),
    ));

    let mut bo = |pin: &str, v: bool| out.push((dev.into(), pin.into(), Signal::Bool(v)));
    // Positional ids, Nintendo labels: A is East, B is South, X is North, Y is West.
    bo("btn_south", b.b);
    bo("btn_east", b.a);
    bo("btn_west", b.y);
    bo("btn_north", b.x);
    bo("btn_rb", b.shoulder);
    bo("btn_rt_dig", b.z);
    bo("btn_rs", b.stick);
    bo("btn_start", b.plus);
    bo("btn_guide", b.home);
    bo("btn_c", b.c);
    bo("btn_paddle_r1", b.sl);
    bo("btn_paddle_r2", b.sr);
}

impl DeviceBackend for Joycon2Backend {
    fn name(&self) -> &'static str {
        "Joy-Con 2"
    }

    fn set_spike_filter(
        &mut self,
        device_id: &str,
        enabled: bool,
        sensitivity_pct: f32,
        window: u8,
    ) {
        // Create on demand: settings are pushed every I/O tick and may arrive
        // before the pad's first poll. `set_config` is a no-op when unchanged.
        let f = self.spike.entry(device_id.to_string()).or_default();
        f.bind_capture(device_id);
        f.set_config(enabled, sensitivity_pct, window);
    }

    fn enumerate(&mut self) -> Vec<PhysicalDevice> {
        // Drop filter state for pads that are gone, so a reconnect starts with
        // a fresh window instead of judging new samples against pre-disconnect
        // ones — and so the map can't grow without bound across a session.
        let live: std::collections::HashSet<String> =
            self.all_pads().iter().map(|p| device_id(&p.key)).collect();
        self.spike.retain(|dev, _| live.contains(dev));
        // A half that comes back starts from nothing pushed, so it is told again.
        self.rumble.retain(|dev, _| live.contains(dev));

        self.all_pads()
            .into_iter()
            // A pad mid-initialisation has no usable signals yet; surfacing it
            // would make pins appear and then read zero for a second or two.
            .filter(|pad| pad.streaming)
            .map(|pad| {
                let kind = kind_for(pad.key.side);
                PhysicalDevice {
                    id: device_id(&pad.key),
                    display_name: pad.display_name.clone(),
                    kind,
                    outputs: layouts::outputs_for(kind),
                    inputs: layouts::inputs_for(kind),
                    // BLE controllers have no HID instance path and Windows
                    // binds no driver to them, so there is no phantom gamepad
                    // for HidHide to mask — and nothing for it to act on.
                    instance_path: None,
                    vid: Some(flexinput_joycon2::NINTENDO_VID),
                    pid: Some(match pad.key.side {
                        Side::Left => flexinput_joycon2::PID_JOYCON2_L,
                        Side::Right => flexinput_joycon2::PID_JOYCON2_R,
                    }),
                }
            })
            .collect()
    }

    fn poll(&mut self) -> Vec<(String, String, Signal)> {
        puffin::profile_function!();
        let pads = self.all_pads();
        let mut out = Vec::with_capacity(pads.len() * 32);
        for pad in pads.iter().filter(|p| p.streaming) {
            let dev = device_id(&pad.key);
            let spike = self.spike.entry(dev.clone()).or_default();
            push_common(&mut out, &dev, pad, spike);
            match pad.key.side {
                Side::Left => push_left(&mut out, &dev, pad),
                Side::Right => push_right(&mut out, &dev, pad),
            }
        }
        out
    }

    /// Route a measured resting drift down to the decoder.
    ///
    /// ❗ Two conversions, and both matter.
    ///
    /// The value arrives in the units the calibration could actually observe:
    /// degrees per second of the field rate (once published on the removed
    /// `probe_rate_*` pins) AFTER [`flexinput_joycon2::reports::field_gain`]. The decoder
    /// subtracts its drift BEFORE that gain — the same place
    /// `RESTING_DRIFT_*` is applied — so the gain has to come back out here, or
    /// the correction lands four times too large on the yaw field and
    /// introduces exactly the drift it was measured to remove.
    ///
    /// The pad also has to be resolved from its device id, which only connected
    /// pads can answer. That is why this is pushed every tick rather than once:
    /// a controller that drops and comes back picks its calibration up again
    /// on the next tick, with no involvement from the UI.
    fn set_gyro_drift(&mut self, device_id_in: &str, drift: Option<[f32; 3]>) {
        let Some(pad) = self
            .all_pads()
            .into_iter()
            .find(|p| device_id(&p.key) == device_id_in)
        else {
            return;
        };
        let pre_gain = drift.map(|d| pre_gain_drift(d, flexinput_joycon2::reports::field_gain()));
        flexinput_joycon2::cal::set_field_drift(pad.key, pre_gain);
    }

    fn take_event_counts(&mut self) -> Vec<(String, u32)> {
        // Both transports, or a wired pad would always display 0 Hz.
        let mut counts = self.dongle.take_event_counts();
        counts.extend(self.usb.take_event_counts());
        counts.extend(self.hub.take_event_counts());
        counts
            .into_iter()
            .map(|(key, n)| (device_id(&key), n))
            .collect()
    }

    fn send(&mut self, device_id_in: &str, pin_id: &str, signal: Signal) {
        // ❗ Every backend is handed every pad's pins; only ours are kept, or
        // the rumble table fills with other backends' pads.
        if !device_id_in.starts_with("jc2:") {
            return;
        }
        // Rumble is gathered here and handed over once per output pass.
        if let Some(out) = self.rumble.get_mut(device_id_in) {
            if out.pins.set(pin_id, signal.as_float()) {
                return;
            }
        } else {
            let mut pins = RumblePins::default();
            if pins.set(pin_id, signal.as_float()) {
                self.rumble.insert(
                    device_id_in.to_string(),
                    RumbleOut {
                        pins,
                        ..Default::default()
                    },
                );
                return;
            }
        }
        let Some(pad) = self
            .hub
            .pads()
            .into_iter()
            .find(|p| device_id(&p.key) == device_id_in)
        else {
            return;
        };
        if pin_id == "player_led" {
            let Signal::Float(v) = signal else { return };
            // 0=off, 0.25=P1 … 1.0=P4, matching the DualSense pin encoding.
            let mask = match (v * 4.0).round() as i32 {
                n @ 1..=4 => 1u8 << (n - 1),
                _ => 0,
            };
            self.hub.set_player_led(pad.key, mask);
        }
    }

    /// Hand each half's rumble to its transport: on a change, and again every
    /// [`RUMBLE_REFRESH`] while it keeps playing. Each transport ignores a key
    /// it does not hold, so all three are told.
    fn end_output_pass(&mut self) {
        let now = Instant::now();
        let due = |out: &RumbleOut, r: &Rumble| {
            out.pushed != Some(*r)
                || (r.is_active()
                    && out
                        .pushed_at
                        .is_none_or(|t| now.duration_since(t) >= RUMBLE_REFRESH))
        };
        if !self.rumble.values().any(|out| due(out, &out.pins.rumble())) {
            return;
        }
        let pads = self.all_pads();
        for (dev, out) in self.rumble.iter_mut() {
            let r = out.pins.rumble();
            if !due(out, &r) {
                continue;
            }
            let Some(pad) = pads.iter().find(|p| device_id(&p.key) == *dev) else {
                continue;
            };
            self.dongle.set_rumble(pad.key, r);
            self.hub.set_rumble(pad.key, r);
            self.usb.set_rumble(pad.key, r);
            out.pushed = Some(r);
            out.pushed_at = Some(now);
        }
    }
}

/// Pin ids the backend actually drives, used by the test below to keep the
/// declared layout and the emitted signals from drifting apart.
#[cfg(test)]
fn emitted_pins(side: Side) -> Vec<(String, String, Signal)> {
    let pad = PadState {
        key: PadKey {
            side,
            address: [0; 6],
        },
        display_name: String::new(),
        connected: true,
        streaming: true,
        // A warm die: `temperature` is a conditional pin (a pad whose block
        // reads zero pushes nothing), so the fixture supplies one to drive it.
        snapshot: flexinput_joycon2::reports::PadSnapshot {
            motion: flexinput_joycon2::reports::Motion {
                temp_c: Some(28.0),
                ..Default::default()
            },
            ..Default::default()
        },
        stick: (0.0, 0.0),
        gyro: [0.0; 3],
        field_rate: [0.0; 3],
        yaw_rate: 0.0,
        pin_rate: [0.0; 3],
        orientation: [0.0; 3],
        orientation_quat: [0.0, 0.0, 0.0, 1.0],
        mouse: Default::default(),
        events: 0,
    };
    let mut out = Vec::new();
    // A throwaway filter per call: these helpers assert the pin VOCABULARY and
    // routing, one snapshot at a time, so there is no stream for a window to
    // span. A fresh filter is off and passes its sample through, which keeps
    // these assertions about the mapping rather than about smoothing.
    let mut spike = SpikeFilter::new();
    push_common(&mut out, "dev", &pad, &mut spike);
    match side {
        Side::Left => push_left(&mut out, "dev", &pad),
        Side::Right => push_right(&mut out, "dev", &pad),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// HD wins while either carrier sounds; otherwise the classic motors, the
    /// strong one low and the weak one high. Pitches read on the layout's own
    /// scale, the one its labels promise.
    #[test]
    fn rumble_pins_pick_hd_over_classic_on_the_layouts_scale() {
        assert_eq!(
            jc2_pitch_scale(),
            PitchScale::DualSense,
            "the hd*_freq labels say 80-500 Hz"
        );
        let mut p = RumblePins::default();
        assert!(p.set("rumble_strong", 0.8));
        assert!(p.set("rumble_weak", 0.2));
        assert!(!p.set("player_led", 0.25), "not a rumble pin");
        assert_eq!(p.rumble(), Rumble::classic(0.8, 0.2));

        p.set("hd_l_amp", 0.5);
        p.set("hd_l_freq", 0.0);
        let r = p.rumble();
        assert_eq!(r.low, Band { hz: 80.0, amp: 0.5 });
        assert_eq!(
            r.high.amp, 0.0,
            "carrier 2 silent: the classic weak motor does not leak in"
        );

        p.set("hd_l_amp", 0.0);
        p.set("hd2_l_amp", 0.3);
        p.set("hd2_l_freq", 1.0);
        assert_eq!(
            p.rumble().high,
            Band {
                hz: 500.0,
                amp: 0.3
            }
        );

        p.set("hd2_l_amp", f32::NAN);
        assert_eq!(
            p.rumble(),
            Rumble::classic(0.8, 0.2),
            "a bad value is silence, not noise"
        );
    }

    /// Every pin the backend emits must be declared in the layout, or a sink
    /// can never bind it and the signal is silently discarded. This is the
    /// failure mode that a new device layout gets wrong most often.
    #[test]
    fn every_emitted_pin_is_declared_in_the_layout() {
        for side in [Side::Left, Side::Right] {
            let kind = kind_for(side);
            let declared: HashSet<String> = layouts::outputs_for(kind)
                .into_iter()
                .map(|p| p.id)
                .collect();
            for (_, pin, _) in emitted_pins(side) {
                assert!(
                    declared.contains(&pin),
                    "{kind:?} emits `{pin}` but does not declare it",
                );
            }
        }
    }

    /// The reverse direction: a declared pin nothing ever drives shows up in
    /// the UI as a dead output. `automap_out` is the documented exception —
    /// the bus port is appended by `outputs_for` and driven elsewhere.
    #[test]
    fn every_declared_pin_is_driven() {
        for side in [Side::Left, Side::Right] {
            let kind = kind_for(side);
            let emitted: HashSet<String> =
                emitted_pins(side).into_iter().map(|(_, p, _)| p).collect();
            for pin in layouts::outputs_for(kind).into_iter().map(|p| p.id) {
                if pin == "automap_out" {
                    continue;
                }
                assert!(
                    emitted.contains(&pin),
                    "{kind:?} declares `{pin}` but never drives it"
                );
            }
        }
    }

    /// Two same-side halves must not collide. An index-based id would, which is
    /// why the BLE address is in there.
    #[test]
    fn two_left_joycons_get_distinct_ids() {
        let a = PadKey {
            side: Side::Left,
            address: [0xAA; 6],
        };
        let b = PadKey {
            side: Side::Left,
            address: [0xBB; 6],
        };
        assert_ne!(device_id(&a), device_id(&b));
        assert!(device_id(&a).starts_with("jc2:joycon2_l:"));
    }

    #[test]
    fn sides_map_to_distinct_kinds_and_slugs() {
        assert_eq!(kind_for(Side::Left), ControllerKind::JoyCon2L);
        assert_eq!(kind_for(Side::Right), ControllerKind::JoyCon2R);
        assert_ne!(
            ControllerKind::JoyCon2L.id_slug(),
            ControllerKind::JoyCon2R.id_slug()
        );
    }

    /// A resting IMU must read zero on every axis, whatever the axis mapping
    /// ends up being — this catches a sign or index slip that leaves a constant
    /// A drift measured on the pins must come back as the rate that produced it.
    ///
    /// The calibration can only observe what the pins publish, which is the
    /// decoder's rate AFTER `FIELD_GAIN`; the decoder subtracts drift BEFORE
    /// it. This is the only step joining the two, and the yaw gain is 4, so an
    /// inverted or forgotten division lands four to sixteen times out — large
    /// enough that the calibration would add far more drift than it removed.
    #[test]
    fn a_drift_measured_on_the_pins_converts_back_to_the_decoder_s_rate() {
        let gain = flexinput_joycon2::reports::field_gain();
        // What the decoder is actually drifting at, in its own pre-gain space.
        let truth = [-0.410_f32, 0.046, -0.034];
        // What the pins therefore show, which is all the calibration can see.
        let on_pins = [truth[0] * gain[0], truth[1] * gain[1], truth[2] * gain[2]];
        let recovered = pre_gain_drift(on_pins, gain);
        for i in 0..3 {
            assert!(
                (recovered[i] - truth[i]).abs() < 1e-6,
                "axis {i}: recovered {} from {}, expected {}",
                recovered[i],
                on_pins[i],
                truth[i],
            );
        }
        // And the conversion must actually DO something on yaw — a silent
        // pass-through would look correct on the two unity axes.
        assert!(
            (on_pins[2] - truth[2]).abs() > 1e-6,
            "the yaw gain is 1, so this test can no longer catch a missing conversion",
        );
    }

    /// bias on the gyro, which would make a gyro-aim patch drift forever.
    #[test]
    fn zero_imu_counts_produce_zero_signal() {
        let (gyro, accel) = canonical_imu([0; 3], [0.0; 3]);
        assert_eq!(gyro, [0.0, 0.0, 0.0]);
        assert_eq!(accel, [0.0, 0.0, 0.0]);
    }

    /// A full-scale ROTATION RATE lands at ±1.0, matching every other pad's
    /// normalisation so gyro-aim sensitivity carries across controllers.
    ///
    /// ❗ This has now been rewritten twice, each time because the UNIT of the
    /// gyro input changed under it. First it fed `i16::MAX` raw counts; then
    /// angle counts per report; now degrees per second, which is what
    /// `OrientationTracker` produces. Each rewrite is a reminder that a test
    /// asserting a number without asserting its unit is barely a test — so the
    /// input here is spelled as a physical rate and nothing else.
    #[test]
    fn full_scale_rotation_rate_normalises_to_one() {
        let (gyro, _) = canonical_imu([0; 3], [GYRO_REF_DPS; 3]);
        // ❗ All three POSITIVE. The old version expected Y and Z negated,
        // inherited from the Switch Pro parser — but that parser signs RAW
        // SENSOR axes, and these rates are differences of angles already in the
        // canonical frame. Negating them again mirrored two axes, which is
        // exactly the "tumbling in all sorts of wrong ways" symptom.
        for (i, g) in gyro.iter().enumerate() {
            assert!((g - 1.0).abs() < 1e-4, "gyro axis {i} = {g}, expected 1.0");
        }
    }

    /// A realistic hand rotation must produce a usable, non-tiny signal.
    ///
    /// Catches "the gyro technically works but the cursor barely moves", which
    /// is how a scale error shows up on hardware rather than as an obvious
    /// failure.
    #[test]
    fn a_brisk_hand_rotation_produces_a_usable_signal() {
        let (gyro, _) = canonical_imu([0; 3], [180.0, 0.0, 0.0]);
        let expect = 180.0 / GYRO_REF_DPS;
        assert!(
            (gyro[0] - expect).abs() < 1e-3,
            "180 deg/s gave {}, expected {expect}",
            gyro[0]
        );
        assert!(gyro[0] > 0.05, "signal too small to aim with: {}", gyro[0]);
    }

    /// The orientation must actually undo the measured tilt.
    ///
    /// This is the property the old three-Euler-angle version could not hold,
    /// and the reason the 3D model tumbled: rotating the measured gravity
    /// vector by the orientation has to land on world up, in every pose. It is
    /// the same geometric check that `gravity_solve` used to reject the old
    /// decode, applied here as a regression test.
    ///
    /// It also pins the SIGN of pitch, which has been wrong in both directions
    /// now — once making the model tumble, once making `gyro_y` read backwards
    /// against every other pad.
    #[test]
    fn the_orientation_brings_measured_gravity_back_to_vertical() {
        use flexinput_joycon2::reports::{tilt_from_accel, to_canonical_accel, ACCEL_LSB_PER_G};
        let g = ACCEL_LSB_PER_G as i32;
        let h = (g as f32 / 2f32.sqrt()) as i32;
        for raw in [
            [0, 0, g],
            [0, g, 0],
            [g, 0, 0],
            [0, h, h],
            [h, 0, h],
            [-h, h, 0],
        ] {
            let c = to_canonical_accel(raw);
            let (roll, pitch) = tilt_from_accel(c);
            // Yaw rotates ABOUT gravity, so it cannot affect this — varied
            // deliberately to prove it does not.
            for yaw in [0.0f32, 1.3, -2.6] {
                let q = canonical_orientation([roll, pitch, yaw]);
                let a = glam::Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32).normalize();
                let up = (q * a).normalize();
                assert!(up.z > 0.999, "raw {raw:?} yaw {yaw} left gravity at {up:?}");
            }
        }
    }

    /// Pitch must be POSITIVE NOSE-UP, matching the canonical contract.
    ///
    /// The contract says `accel_x > 0` when the nose tilts up and `gyro_y` is
    /// pitch positive nose-up, so the angle has to rise with canonical x.
    /// Getting this backwards inverts `gyro_y` against every other pad while
    /// still producing a perfectly self-consistent orientation — which is why
    /// it needs its own test rather than being implied by the gravity check.
    #[test]
    fn pitch_is_positive_nose_up_and_roll_positive_right_grip_down() {
        use flexinput_joycon2::reports::{tilt_from_accel, ACCEL_LSB_PER_G};
        let g = ACCEL_LSB_PER_G as i32;
        // Canonical accel: nose up puts gravity on +x.
        let (_, pitch) = tilt_from_accel([g, 0, 0]);
        assert!(
            pitch > 1.0,
            "nose-up pitch should be strongly positive, got {pitch}"
        );
        // Right grip down puts gravity on +y.
        let (roll, _) = tilt_from_accel([0, g, 0]);
        assert!(
            roll > 1.0,
            "right-grip-down roll should be positive, got {roll}"
        );
    }

    /// One g of gravity must read as 1/8 of full scale, since the graph's
    /// accel reference is ±8 g. Anchors the measured 4096 LSB/g against the
    /// shared normalisation so a change to either is caught.
    #[test]
    fn one_g_reads_as_an_eighth_of_full_scale() {
        let lsb = flexinput_joycon2::reports::ACCEL_LSB_PER_G as i32;
        // Raw axis 1 is the canonical FORWARD axis — see `to_canonical_accel`.
        let (_, accel) = canonical_imu([0, lsb, 0], [0.0; 3]);
        assert!((accel[0] - 0.125).abs() < 1e-4, "1 g read as {}", accel[0]);

        // And a full-scale +/-8 g excursion saturates at +/-1.0.
        let (_, accel) = canonical_imu([0, lsb * 8, 0], [0.0; 3]);
        assert!((accel[0] - 1.0).abs() < 1e-3, "8 g read as {}", accel[0]);
    }

    /// The canonical permutation itself, stated as the contract rather than as
    /// three index swaps — so a future change has to disagree with the CONTRACT
    /// to break it, not merely with the previous implementation.
    #[test]
    fn accel_lands_in_the_canonical_forward_side_vertical_frame() {
        use flexinput_joycon2::reports::ACCEL_LSB_PER_G;
        let lsb = ACCEL_LSB_PER_G as i32;
        let axis_of = |raw: [i32; 3]| {
            let (_, a) = canonical_imu(raw, [0.0; 3]);
            a
        };
        // Grip flat, face up: gravity on canonical +z and nothing else.
        let flat = axis_of([0, 0, lsb]);
        assert!(
            flat[2] > 0.12 && flat[0].abs() < 1e-3 && flat[1].abs() < 1e-3,
            "flat {flat:?}"
        );
        // Raw 1 is forward; raw 0 is side, INVERTED. Both were passed straight
        // through before, which put this pad's accel in a different order and
        // sign from the DualSense and Switch Pro on the same motion.
        assert!(
            axis_of([0, lsb, 0])[0] > 0.12,
            "raw axis 1 must be canonical +x"
        );
        assert!(
            axis_of([lsb, 0, 0])[1] < -0.12,
            "raw axis 0 must be canonical -y"
        );
    }

    #[test]
    fn player_led_float_maps_to_a_single_lamp_bit() {
        // Encoding shared with the DualSense pin: 0=off, 0.25=P1 … 1.0=P4.
        let mask = |v: f32| match (v * 4.0).round() as i32 {
            n @ 1..=4 => 1u8 << (n - 1),
            _ => 0,
        };
        assert_eq!(mask(0.0), 0b0000);
        assert_eq!(mask(0.25), 0b0001);
        assert_eq!(mask(0.5), 0b0010);
        assert_eq!(mask(0.75), 0b0100);
        assert_eq!(mask(1.0), 0b1000);
    }
}
