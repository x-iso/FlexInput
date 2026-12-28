//! Which way is down, the way JoyShockMapper knows it.
//!
//! JSM takes gravity from its motion library, GamepadMotionHelpers (Julian "Jibb"
//! Smart, MIT - `licenses/GamepadMotionHelpers.txt`), and this is that estimate,
//! step for step (`Motion::Update`), so everything here that measures against
//! gravity - the JSM module's gyro spaces, motion stick, lean and steering, the
//! 3DOF module's Player, World and Orient, and Gyro to Stick Rotation's World -
//! reads the same "down" JSM does.
//!
//! Gravity stays put in the world while the pad turns under it, so in the pad's
//! frame it turns back by exactly the gyro's turn, every sample: that carries it
//! through any turn however fast. The accelerometer only pulls it in - quickly
//! while the pad is still, slowly while it is being shaken (a shake is
//! acceleration, not tilt), and barely at all once it is close, unless the pad is
//! turning - which takes out the gyro's drift without letting accelerometer noise
//! wobble it. (Low-passing the accelerometer alone, as this codebase did before,
//! lags every tilt by its whole time constant.)
//!
//! It keeps the library's orientation as well (`GetOrientation`): the gyro's turns
//! added up, its tilt held to that gravity every sample - the pad as it really is,
//! but for a heading that only the gyro knows. Orient reads where the nose points
//! off it.
//!
//! Units are the library's: gyro in degrees per second, accelerometer in g. It is
//! worked in the gyro's basis, (forward, right, down), which is right-handed; the
//! accelerometer arrives in (forward, left, up) and is turned into it here.

use glam::{Quat, Vec3};

/// `ShortSteadinessHalfTime`: how quickly the shake measure forgets, seconds.
const SHAKE_HALF_LIFE_S: f32 = 0.25;
/// `GravityCorrectionShakinessMinThreshold` / `MaxThreshold`, in g: below the
/// first the pad is still, above the second it is being shaken.
const SHAKE_MIN: f32 = 0.01;
const SHAKE_MAX: f32 = 0.4;
/// `GravityCorrectionStillSpeed` / `ShakySpeed`: how fast the accelerometer pulls
/// gravity in, in g per second (about radians per second for a small error).
const STILL_SPEED: f32 = 1.0;
const SHAKY_SPEED: f32 = 0.1;
/// `GravityCorrectionGyroFactor` / `MinimumSpeed`: the pull is capped at this
/// share of the turn rate (rad/s), or the minimum...
const GYRO_FACTOR: f32 = 0.1;
const MIN_SPEED: f32 = 0.01;
/// ...`GravityCorrectionGyroMinThreshold` / `MaxThreshold`: ...once gravity is
/// within this far of the accelerometer (g); further out the cap lifts.
const CLOSE_MIN: f32 = 0.05;
const CLOSE_MAX: f32 = 0.25;

/// The estimate's running state.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GravityFusion {
    /// Gravity, in g, in the gyro's basis. Starts at nothing and grows toward the
    /// accelerometer, as the library's does; only its direction is read.
    grav: Vec3,
    /// The accelerometer smoothed, turned with the pad like gravity, for the shake
    /// measure.
    smooth_accel: Vec3,
    /// How hard the pad is being shaken, in g: peak-held, then forgotten.
    shakiness: f32,
    /// The pad's orientation, body to world, both in (forward, right, down) - the
    /// world's down along +z - its tilt held to `grav`. Identity at the start.
    quat: Quat,
}

/// How many `f32`s [`GravityFusion::store`] writes.
pub const GRAVITY_FUSION_LEN: usize = 11;

impl GravityFusion {
    /// One sample. `gyro_dps` is the bus's gyro - (roll, pitch, yaw), which is
    /// (forward, right, down) - in degrees per second, as it physically turns;
    /// `accel` the bus's accelerometer in g, (forward, left, up), `None` when the
    /// pad has none. Returns which way is down, in the gyro's basis, or `None`
    /// while nothing is known.
    pub fn update(&mut self, gyro_dps: Vec3, accel: Option<Vec3>, dt: f32) -> Option<Vec3> {
        let a = accel.map(|a| Vec3::new(a.x, -a.y, -a.z));
        // The library skips a sample whose six readings are all zero: a pad that
        // reports nothing yet.
        if gyro_dps == Vec3::ZERO && a.is_none_or(|a| a == Vec3::ZERO) {
            return self.down();
        }
        let angle_speed = gyro_dps.length().to_radians();
        // What is fixed in the world turns back by the pad's turn.
        let back = if angle_speed > 0.0 && dt > 0.0 {
            Quat::from_axis_angle(gyro_dps / gyro_dps.length(), -angle_speed * dt)
        } else {
            Quat::IDENTITY
        };
        self.grav = back * self.grav;
        // The orientation turns with the pad: a turn in its own frame, so on the right.
        if angle_speed > 0.0 && dt > 0.0 {
            self.quat = (self.quat * back.inverse()).normalize();
        }
        let Some(a) = a.filter(|a| a.length_squared() > 0.0) else {
            return self.down();
        };
        // Shakiness: how far the reading is from its own recent average, peak-held
        // and forgotten with a quarter-second half-life.
        self.smooth_accel = back * self.smooth_accel;
        let forget = 2f32.powf(-dt.max(0.0) / SHAKE_HALF_LIFE_S);
        self.shakiness = (self.shakiness * forget).max((a - self.smooth_accel).length());
        self.smooth_accel = a + (self.smooth_accel - a) * forget;

        // Close the gap to where the accelerometer says down is (gravity's length
        // taken as 1 g, the library's figure with no calibration samples).
        let target = -a / a.length();
        let gap = target - self.grav;
        let dist = gap.length();
        let shaken = ((self.shakiness - SHAKE_MIN) / (SHAKE_MAX - SHAKE_MIN)).clamp(0.0, 1.0);
        let mut speed = STILL_SPEED + (SHAKY_SPEED - STILL_SPEED) * shaken;
        let gyro_cap = (angle_speed * GYRO_FACTOR).max(MIN_SPEED);
        if speed > gyro_cap {
            let far = ((dist - CLOSE_MIN) / (CLOSE_MAX - CLOSE_MIN)).clamp(0.0, 1.0);
            speed = gyro_cap + (speed - gyro_cap) * far;
        }
        let step = speed * dt.max(0.0);
        if dist > 0.0 && step < dist {
            self.grav += gap / dist * step;
        } else {
            self.grav = target;
        }
        // And the orientation's tilt is gravity's: turned in the world so the gravity
        // it carries points straight down. This is JSM's library's law, kept as the
        // library has it - the motion stick and the gravity spaces want the
        // accelerometer's answer at once. It is also the pose `GYRO_SPACE = ORIENT`
        // measures its aim against and its preview draws, exactly as the 3DOF module
        // steps this same pose into its `NoseAim`: the pose the pad is drawn with and
        // the pose the pointer rides are one, and the tilt being held to gravity is
        // what keeps the pointer on the nose - a pose integrated from the gyro alone
        // carries its tilt error into the aim's elevation, at the turn rate times the
        // sine of that error, and wanders.
        if let Some(d) = self.down() {
            let world = self.quat * d;
            self.quat = (Quat::from_rotation_arc(world, Vec3::Z) * self.quat).normalize();
        }
        self.down()
    }

    /// The pad's orientation, body to world, in (forward, right, down) with the
    /// world's down along +z: tilt from gravity, heading from the gyro alone.
    pub fn orientation(&self) -> Quat {
        self.quat
    }

    /// Which way is down, in the gyro's (forward, right, down) basis.
    pub fn down(&self) -> Option<Vec3> {
        (self.grav.length_squared() > 1e-12).then(|| self.grav.normalize())
    }

    /// Take the pose as it stands for the neutral heading: turn the world
    /// frame about gravity until the nose faces forward. Tilt and roll ride
    /// the accelerometer's word on gravity and stay exactly as they are -
    /// heading is the one thing gravity can never measure (a pad flat on
    /// the table reads the same turned to the wall as to the window), and
    /// the one thing a Reset can retake. Gravity is untouched: the turn is
    /// about the vertical itself, and the orientation carries it to gravity
    /// unchanged. A nose at straight up or straight down has no heading to
    /// retake: it is left as it stands.
    pub fn reanchor_heading(&mut self) {
        let n = self.quat * Vec3::X;
        if n.x * n.x + n.y * n.y < 1e-6 {
            return;
        }
        let az = n.y.atan2(n.x);
        self.quat = (Quat::from_rotation_z(-az) * self.quat).normalize();
    }

    /// Take the pose back to identity - the pad starts facing forward, as a
    /// module's Reset leaves its drawn pose - while gravity stays exactly as it
    /// is: the tilt snap brings the pose's tilt to what the accelerometer says
    /// within a few ticks, as it does at a start. The heading goes with it, which
    /// is the point: the pose is a memory of the turns since the last start, and
    /// a start is what a config reload is.
    pub fn reset_orientation(&mut self) {
        self.quat = Quat::IDENTITY;
    }

    /// Kept in a node's `aux_f32` (the 3DOF module's state is a flat array).
    pub fn load(s: &[f32]) -> Self {
        let q = Quat::from_xyzw(s[7], s[8], s[9], s[10]);
        GravityFusion {
            grav: Vec3::new(s[0], s[1], s[2]),
            smooth_accel: Vec3::new(s[3], s[4], s[5]),
            shakiness: s[6],
            // Zeros are a state never written: start level.
            quat: if q.length_squared() > 0.5 { q.normalize() } else { Quat::IDENTITY },
        }
    }

    pub fn store(&self, s: &mut [f32]) {
        s[..GRAVITY_FUSION_LEN].copy_from_slice(&[
            self.grav.x,
            self.grav.y,
            self.grav.z,
            self.smooth_accel.x,
            self.smooth_accel.y,
            self.smooth_accel.z,
            self.shakiness,
            self.quat.x,
            self.quat.y,
            self.quat.z,
            self.quat.w,
        ]);
    }
}

/// How many `f32`s [`NoseAim::store`] writes.
pub(crate) const NOSE_AIM_LEN: usize = 3;

/// `Orient` (3DOF to 2D) and `GYRO_SPACE = ORIENT` (the JSM module): the aim is
/// the pad's turn - its yaw about gravity and its own pitch, added up - and the
/// mode's output is where that aim moved this tick.
///
/// The camera this replaces integrated a heading of its own from the gyro's yaw
/// axis, gravity holding only the pitch, with no absolute reference for the
/// heading: a tumble left the pointer where its integration had arrived - near
/// the poles held back by a cap, repaying the debt by a share of later moves,
/// giving up past 60° - and nothing but a Reset brought the pointer and the pad
/// back together. That was the desync players felt over the top.
///
/// A rate - not a position - is what makes this work at the poles, the way
/// World mode's output always has: the nose's azimuth is singular at straight
/// up, and a heading read from it freezes, clips and jumps a half turn there
/// (the offset seen when the nose bends round the pole). Integrated rates have
/// no such point. The heading is the pad's turn about gravity - World's own X,
/// the same number and the same sign, so the pointer goes where the pad turns
/// in the world at any tilt. The elevation is the pad's own pitch (the gyro
/// along its right axis), carried past 90 by the integral: a pad pitched 130
/// reads 130, upside down with the pad, looping whole. A yaw at the pole is a
/// turn about gravity, so the pointer circles as the mouse does; a pitch over
/// the top turns about nothing vertical, so the heading does not budge through
/// the flip; a twist about a raised nose is a turn about gravity by its share,
/// as World takes it, and about the pad's own pitch not at all. The preview's
/// pad is the pad as gravity holds it, and the dot rides the aim: the mouse,
/// the dot and its trail are the same added-up numbers, so they cannot part -
/// no cap, no debt, no singularity. A Reset, or Auto re-centre, retakes the
/// heading at the pose as it stands (the world frame turns with
/// [`GravityFusion::reanchor_heading`]) and starts the aim on the nose there:
/// heading 0, elevation the nose's height, the pointer moved nowhere
/// (ease-in belongs to steering modes, never to a pointer).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct NoseAim {
    /// The pad's turn about gravity, degrees right +, added up: World's own
    /// heading.
    h: f32,
    /// The pad's own pitch, degrees up +, added up (the gyro along the pad's
    /// right axis): 90 at straight up, carried on past it over the top, a pad
    /// pitched 130 reading 130.
    e: f32,
    /// False until the first sample: the aim starts at neutral, moving
    /// nothing.
    valid: bool,
}

/// A difference of angles, the short way round: -180..180.
fn wrap180(d: f32) -> f32 {
    (d + 180.0).rem_euclid(360.0) - 180.0
}

/// A difference of chart elevations, mod a whole turn: -180..180.
fn wrap360(d: f32) -> f32 {
    (d + 180.0).rem_euclid(360.0) - 180.0
}

impl NoseAim {
    pub fn load(s: &[f32]) -> Self {
        NoseAim { h: s[0], e: s[1], valid: s[2] > 0.5 }
    }

    pub fn store(&self, s: &mut [f32]) {
        s[..NOSE_AIM_LEN].copy_from_slice(&[
            self.h,
            self.e,
            if self.valid { 1.0 } else { 0.0 },
        ]);
    }

    /// Where the aim sits: the pad's yaw and pitch, added up.
    pub fn aim(&self) -> (f32, f32) {
        (self.h, self.e)
    }

    /// Start over at the neutral the Reset made: heading 0 (the world
    /// frame turns with [`GravityFusion::reanchor_heading`], so the nose
    /// faces forward from here) and the elevation at the nose's own height
    /// `e`, so the aim sits on the nose at the new neutral and moves
    /// nothing (the pointer is a mouse: what a Reset buys is that the
    /// pad's turns from here read from there).
    pub fn aim_at(&mut self, e: f32) {
        *self = NoseAim { h: 0.0, e, valid: true };
    }

    /// One tick: the pad's orientation (held to gravity) is `q`, the gyro
    /// `gyro_dps` in the orientation's (forward, right, down) basis, measured
    /// from the neutral `hold`. Returns how far the aim moved - the pad's turn
    /// about gravity (right +) and its own pitch (up +), degrees - and whether the
    /// aim has just started (and moved nowhere).
    ///
    /// Both modules that use it hand over the pose their preview draws: the 3DOF
    /// steps its fused `pad_q` straight in, and the JSM module's `Motion` the fused
    /// pose of the very same `GravityFusion` it measures its gravity spaces with.
    /// That is the whole of the anti-drift discipline - model, dot, chart and mouse
    /// off one pose, held to gravity, so the pointer cannot take on a tilt of its
    /// own. A pose integrated from the gyro alone is a pose with no reference: its
    /// tilt error rides the aim's elevation at `rate × sin(tilt)` and its heading
    /// rides the gyro's bias, and the pointer walks off the nose it is meant to be.
    pub fn step(&mut self, q: Quat, gyro_dps: Vec3, dt: f32, hold: Option<Quat>) -> (f32, f32, bool) {
        let v = hold.map_or(q, |h| (q * h.inverse()).normalize());
        self.step_on(v * Vec3::X, v.inverse() * Vec3::Z, gyro_dps, dt)
    }

    /// The same tick, measured on a nose and a down handed over as the gyro basis'
    /// own vectors, which is what to do when the pose is held somewhere other than
    /// gravity - the caller says which nose and which down, and this integrates
    /// against them.
    pub fn step_on(&mut self, nose: Vec3, down: Vec3, gyro_dps: Vec3, dt: f32) -> (f32, f32, bool) {
        if !self.valid {
            // The first sample: start on the nose, not below it.
            self.aim_at((-nose.z).clamp(-1.0, 1.0).asin().to_degrees());
            return (0.0, 0.0, true);
        }
        // Rates, each in its own one basis: the gyro reads in the pad's
        // (forward, right, down) frame. The heading's rate is the gyro's
        // component along the WORLD's down - the pad's turn about gravity,
        // right +, World mode's own X, the same rate and the same sign. The
        // elevation's rate is the gyro's component along the PAD's own right:
        // its own pitch, nose-up +, carried past 90 by the integral. Straight
        // up, straight down and the flip in between are unremarkable ticks.
        let d_h = gyro_dps.dot(down) * dt;
        let d_e = gyro_dps.y * dt;
        self.h = wrap180(self.h + d_h);
        self.e = wrap360(self.e + d_e);
        (d_h, d_e, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 1000.0;

    /// A pad's true pose (canonical body to world) and what it reads: the gyro in
    /// (forward, right, down) deg/s, the accelerometer's up in (forward, left, up).
    fn reading(q: Quat, w_canon_dps: Vec3) -> (Vec3, Vec3) {
        let up = q.inverse() * Vec3::Z;
        (Vec3::new(w_canon_dps.x, -w_canon_dps.y, -w_canon_dps.z), up)
    }

    /// The true down, in the gyro's basis.
    fn true_down(q: Quat) -> Vec3 {
        let up = q.inverse() * Vec3::Z;
        Vec3::new(-up.x, up.y, up.z)
    }

    fn settle(f: &mut GravityFusion, q: Quat, secs: f32) {
        for _ in 0..(secs / DT) as usize {
            let (g, a) = reading(q, Vec3::ZERO);
            f.update(g, Some(a), DT);
        }
    }


    // Down is known from the first reading: it starts at nothing and grows, but
    // points the accelerometer's way at once.
    #[test]
    fn the_first_reading_says_which_way_is_down() {
        let mut f = GravityFusion::default();
        assert_eq!(f.down(), None);
        let d = f.update(Vec3::ZERO, Some(Vec3::Z), DT).unwrap();
        assert!((d - Vec3::Z).length() < 1e-5, "{d:?}");
    }

    // Tipped 60° in a tenth of a second, down is still where it is: the gyro
    // carried it. A low-passed accelerometer would still be most of the way flat.
    #[test]
    fn the_gyro_carries_down_through_a_quick_tilt() {
        let mut f = GravityFusion::default();
        let mut q = Quat::IDENTITY;
        settle(&mut f, q, 3.0);
        let axis = Vec3::NEG_Y; // nose up, about the pad's own left
        let n = 100;
        for _ in 0..n {
            q = (q * Quat::from_axis_angle(axis, (60.0f32 / n as f32).to_radians())).normalize();
            let (g, a) = reading(q, axis * (60.0 / (n as f32 * DT)));
            f.update(g, Some(a), DT);
        }
        let err = f.down().unwrap().angle_between(true_down(q)).to_degrees();
        assert!(err < 0.5, "down is {err}° off after the tilt");
    }

    // Shaken while held still - the accelerometer swinging a quarter g side to
    // side - down barely moves: a shake isn't a tilt.
    #[test]
    fn a_shake_is_not_a_tilt() {
        let mut f = GravityFusion::default();
        settle(&mut f, Quat::IDENTITY, 3.0);
        for k in 0..1000 {
            let side = 0.25 * (k as f32 * DT * std::f32::consts::TAU * 6.0).sin();
            f.update(Vec3::ZERO, Some(Vec3::new(0.0, side, 1.0)), DT);
        }
        let err = f.down().unwrap().angle_between(Vec3::Z).to_degrees();
        assert!(err < 2.0, "a second's shake moved down {err}°");
    }

    // The gyro's own error is pulled back out: told the pad turned when it didn't,
    // down drifts with it, and the still accelerometer brings it home.
    #[test]
    fn the_accelerometer_takes_out_the_gyros_drift() {
        let mut f = GravityFusion::default();
        settle(&mut f, Quat::IDENTITY, 3.0);
        // Half a second of a phantom 40°/s roll: 20° of error.
        for _ in 0..500 {
            f.update(Vec3::new(40.0, 0.0, 0.0), Some(Vec3::Z), DT);
        }
        let off = f.down().unwrap().angle_between(Vec3::Z).to_degrees();
        assert!(off > 5.0, "the drift is the gyro's: {off}°");
        settle(&mut f, Quat::IDENTITY, 3.0);
        let err = f.down().unwrap().angle_between(Vec3::Z).to_degrees();
        assert!(err < 3.0, "{err}° left after three still seconds");
    }

    // The orientation it keeps is the pad's, tilt and all, through a turn that
    // goes over the top: its nose where the pad's is.
    #[test]
    fn its_orientation_is_the_pads_over_the_top() {
        let mut f = GravityFusion::default();
        let mut q = Quat::IDENTITY;
        settle(&mut f, q, 1.0);
        let axis = Vec3::NEG_Y; // nose up
        for _ in 0..400 {
            q = (q * Quat::from_axis_angle(axis, 0.3f32.to_radians())).normalize();
            let (g, a) = reading(q, axis * (0.3 / DT));
            f.update(g, Some(a), DT);
        }
        // 120° up: over the top, pointing back and up. The library's world is
        // (forward, right, down); the pad's canonical (forward, left, up).
        let nose = f.orientation() * Vec3::X;
        let real = q * Vec3::X;
        let real = Vec3::new(real.x, -real.y, -real.z);
        assert!(nose.angle_between(real).to_degrees() < 1.0, "{nose:?} vs {real:?}");
    }

    // The chart is an integrator of rates, which is what makes it continuous
    // everywhere it needs to be: the heading is the pad's turn about gravity -
    // World's own X - and the elevation is the pad's own pitch, the gyro along
    // its right axis, carried past 90 instead of folding back. A pad tumbled
    // through the world - over the top, rolled, turned - answers an aim whose
    // every tick is the gyro's own motion, never more; and a pad that only
    // yaws and pitches (no roll about a tilted nose) carries the aim exactly
    // on the nose, height and all, over the top and back.
    #[test]
    fn the_aim_is_the_pads_turn_whatever_the_path() {
        let mut f = GravityFusion::default();
        let mut q = Quat::IDENTITY;
        settle(&mut f, q, 0.5);
        let mut aim = NoseAim::default();
        aim.aim_at(0.0); // the flat pose, taken as neutral
        // The pad's turn about gravity, read off the gyro in the world's
        // frame: the heading is this exactly, at every tilt.
        let mut yaw = 0.0f32;
        for k in 0..4000 {
            let leg = k / 100;
            // Yaws about the world's vertical, in the body's terms; pitches
            // about the pad's own right; rolls about the pad's own nose. The
            // first pair, from the flat start, carries no roll: there the aim
            // is exactly the nose.
            let w = match leg % 6 {
                0 => q.inverse() * (Vec3::Z * 120.0),
                1 => Vec3::NEG_Y * -260.0,
                2 => Vec3::X * 90.0,
                3 => q.inverse() * (Vec3::Z * -150.0),
                4 => Vec3::NEG_Y * 300.0,
                _ => Vec3::X * -140.0,
            };
            let (g, a) = reading(q, w);
            f.update(g, Some(a), DT);
            q = (q * Quat::from_scaled_axis(w * DT.to_radians())).normalize();
            let (d_h, d_e, _) = aim.step(f.orientation(), g, DT, None);
            let (h, e) = aim.aim();
            let move_deg = w.length() * DT;
            assert!(d_h.abs() <= move_deg + 0.05, "the heading never out-moves the pad: {d_h} of {move_deg}");
            assert!(d_e.abs() <= move_deg + 0.05, "nor does the elevation: {d_e} of {move_deg}");
            // The vertical share of this tick's turn, in the world's frame: a
            // yaw right (about the world's down) is +.
            yaw = wrap180(yaw - (q * w).z * DT);
            assert!(
                wrap180(h - yaw).abs() < 0.4,
                "the heading is the pad's turn about gravity, at every tilt: {h} vs {yaw}"
            );
            // After the legs from the flat start that carry no roll about a
            // tilted nose, the pad's own pitch is the nose's height, and the
            // aim is exactly on the nose. (Later, a world yaw with the pad's
            // right edge up IS a pitch in the pad's own frame - the elevation
            // is the pad's own pitch, by design, and only a roll-free prefix
            // equals the nose's height.)
            if (k + 1) % 100 == 0 && leg <= 1 {
                // The nose, as the world reads it: heading its azimuth (right
                // +), height its elevation (up +), and the pad's over.
                let nose = f.orientation() * Vec3::X;
                let az = nose.y.atan2(nose.x).to_degrees();
                let el = -nose.z.asin().clamp(-1.0, 1.0).to_degrees(); // the world's z is down
                let over = (f.orientation() * Vec3::NEG_Z).z > 0.0;
                let own = if over { 180.0 - el } else { el };
                assert!(
                    wrap180(h - az).abs() < 0.4,
                    "after a roll-free leg the heading is the nose's azimuth: {h} vs {az}"
                );
                assert!(
                    wrap360(e - own).abs() < 0.4,
                    "and the elevation the nose's height, carried: {e} vs {own} (el {el}, over {over})"
                );
            }
        }
    }

    // Over the top the chart is continuous: a straight pitch through vertical
    // moves the heading not at all (a pitch about the pad's right is no turn
    // about gravity), carries the elevation on past 90 - up with the nose,
    // and back down the far side - and no tick of the stream out-moves the
    // pad. This is the case that used to clip, curve and leave an offset.
    #[test]
    fn the_aim_carries_over_the_top_without_a_jump() {
        let mut aim = NoseAim::default();
        aim.aim_at(0.0);
        // Flat, then straight up past 90 and on to 130, about the pad's right.
        let axis = Vec3::NEG_Y; // nose up, about the pad's own right
        let dt = 1.0 / 60.0;
        let mut q = Quat::IDENTITY;
        let mut jump = 0.0f32;
        for _ in 0..260 {
            q = (q * Quat::from_axis_angle(axis, 0.5f32.to_radians())).normalize();
            let w = axis * (0.5 / dt); // canonical angular velocity
            let g = Vec3::new(w.x, -w.y, -w.z); // in (F, R, D)
            let (d_h, d_e, _) = aim.step(q, g, dt, None);
            jump = jump.max(d_h.abs().max(d_e.abs()));
        }
        assert!(jump <= 0.55, "no tick out-moves the pad's own half degree: {jump}");
        let (h, e) = aim.aim();
        assert!((e.abs() - 130.0).abs() < 0.01, "the pitch carried on past straight up: {e}");
        assert!(h.abs() < 0.01, "and the heading never budged: {h}");
    }

    #[test]
    fn it_keeps_in_a_flat_array() {
        let mut f = GravityFusion::default();
        f.update(Vec3::new(10.0, -5.0, 3.0), Some(Vec3::new(0.1, 0.2, 0.9)), DT);
        let mut s = [0.0; GRAVITY_FUSION_LEN];
        f.store(&mut s);
        assert_eq!(GravityFusion::load(&s), f);
    }
}
