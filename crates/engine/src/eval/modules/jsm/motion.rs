//! Gravity, and everything JSM measures against it: the lean buttons, the motion
//! stick, and the gyro spaces that separate turning from leaning.
//!
//! ## Where gravity comes from
//!
//! JSM asks its motion library, GamepadMotionHelpers, for a fused gravity
//! estimate, and so does this: [`GravityFusion`] is that estimate step for step.
//! The gyro carries gravity through every turn as it happens; the accelerometer
//! only pulls it in, slower while the pad is shaken. (This low-passed the
//! accelerometer once, half a second behind, which read a quick tilt as the pad
//! still held the old way - the split between turning and leaning came apart
//! exactly when it moved.)
//!
//! ## Which way round the axes go
//!
//! This is the one place in the module where accelerometer and gyro readings are
//! combined, and on our bus **they are not in the same basis**. Written against
//! the pad's own body axes — F forward out of the USB end, R the player's right, U
//! out of the face:
//!
//! * our **accel** components are in `(F, -R, U)`;
//! * our **gyro** components are in `(F, R, -U)`.
//!
//! Both are right-handed, so nothing looks wrong until something combines them —
//! which is exactly what the gravity gyro spaces do. So both are converted here
//! into JSM's own frame and the maths is done there, rather than trusting the two
//! to agree. JSM's frame is `(R, U, F)`: X is the pitch axis, Y the yaw axis, Z
//! the roll axis, which is why `MOUSE_X_FROM_GYRO_AXIS` defaults to `Y`.
//!
//! An accelerometer at rest reads the direction that is *up* (the reaction to
//! gravity), so gravity is the negative of it. Putting the two together:
//!
//! | JSM | from our accel | from our gyro |
//! | --- | --- | --- |
//! | X (right / pitch) | `accel_y` | `gyro_y` |
//! | Y (up / yaw) | `-accel_z` | `-gyro_z` |
//! | Z (forward / roll) | `-accel_x` | `gyro_x` |
//!
//! Checks: flat and face up our accel is `(0, 0, 1)`, giving JSM gravity
//! `(0, -1, 0)` — straight down its Y, which is what its motion stick reads as
//! centred. Nose up 90° gives `(1, 0, 0)` → `(0, 0, -1)`, gravity along -Z, so its
//! forward axis points at the sky. Right grip down gives `accel_y = 1` → gravity
//! along +X, the pad's right. The gyro column is the same mapping phase 3 derived
//! independently from what JSM's *defaults* have to do, which is a reassuring
//! place for two derivations to meet.

use glam::Vec3;

use super::analog::{Orientation, StickCfg};
use crate::eval::modules::{GravityFusion, NoseAim};

/// JSM's gyro spaces. The first is phase 3's; the rest are measured against
/// gravity and are what this file adds.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Space {
    /// `LOCAL`: the pad's own axes, picked by the two axis masks.
    #[default]
    Local,
    /// Turning the pad about gravity turns the camera.
    PlayerTurn,
    /// Leaning the pad about gravity turns the camera.
    PlayerLean,
    /// As `PLAYER_TURN`, but pitch is measured against the world too.
    WorldTurn,
    WorldLean,
    /// `YAW_PLUS_ROLL`, from the custom-curve fork: pitch on the vertical and yaw
    /// with a share of roll mixed in. Needs no gravity — see `cc.rs`.
    YawPlusRoll,
    /// `ORIENT`, FlexInput's own: the camera follows where the pad's nose points — how
    /// fast its heading and its elevation change, so added up they land where it points
    /// whatever path it took. The same as 3DOF to 2D's Orient.
    Orient,
}

impl Space {
    /// Does this space need to know which way is down?
    pub fn needs_gravity(self) -> bool {
        !matches!(self, Space::Local | Space::YawPlusRoll)
    }
}

/// What the motion side of a config is configured with.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Settings {
    pub space: Space,
    /// `LEAN_THRESHOLD`, in degrees of side tilt.
    pub lean_threshold: f32,
    /// `LOCAL_AXIS_OFFSET`, in degrees: FlexInput's own addition, not JSM's, and
    /// modelled on Steam Input's local-space pitch offset.
    ///
    /// Stock `LOCAL` takes the pad lying flat as neutral, so its yaw is a turn
    /// about the axis out of the pad's face. Nobody holds a pad like that: the
    /// usual grip has the far edge raised, and turning the body then turns the pad
    /// about an axis that is tilted back from its face — partly yaw, partly roll —
    /// so only part of the turn reaches the camera. This says how far the neutral
    /// hold is pitched, and measures yaw and roll about that neutral instead (see
    /// [`neutral_pitch`]). Pitch itself is untouched. Positive is the far (trigger)
    /// edge raised. Zero is exactly stock `LOCAL`.
    pub local_axis_offset: f32,
    /// `GYRO_AUTO_RECENTRE`, FlexInput's own: retake the aim's heading when the pad
    /// has been turning slower than `GYRO_AUTO_RECENTRE_SPEED` for
    /// `GYRO_AUTO_RECENTRE_SECS` — the JSM side of the 3DOF module's
    /// `orient_auto_recenter`.
    ///
    /// Why it is needed: gravity holds the pose's tilt and roll honest, and can
    /// never measure the heading (a pad flat on the table reads the same turned to
    /// the wall as to the window). `ORIENT`'s aim integrates exactly that axis, so
    /// it is the one that wanders, tick by tick, with nothing to pull it back. The
    /// re-centre takes the pose as it stands for the neutral: the nose is declared
    /// to be where the pointer already is, and the pad's turns from there read from
    /// there. Off by default, because a re-centre is a discontinuity in the
    /// pose's meaning and the mode is built not to need one.
    pub auto_recenter: bool,
    /// How slow is "still", in degrees per second of gyro.
    pub auto_recenter_speed: f32,
    /// How long it has to stay that slow, in seconds.
    pub auto_recenter_secs: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            space: Space::default(),
            lean_threshold: 15.0,
            local_axis_offset: 0.0,
            auto_recenter: false,
            auto_recenter_speed: 1.0,
            auto_recenter_secs: 3.0,
        }
    }
}

/// The motion side's running state.
#[derive(Default)]
pub struct Motion {
    /// Which way is down, as JSM's motion library keeps it — and the pad's
    /// orientation as the library keeps it with it (`GravityFusion::orientation`),
    /// which is what the preview draws the pad with and what the `ORIENT` aim is
    /// stepped on: one pose, model and pointer both, exactly as the 3DOF module
    /// shapes its Orient. The library's pose is the gyro's turns added up with its
    /// tilt held to gravity every sample, so the nose it draws is the pad's nose and
    /// the aim measured on it cannot take on a tilt of its own; a pose integrated
    /// from the gyro alone has no reference at all, and its tilt error rides the
    /// pointer's elevation at `rate × sin(error)` — the drift that put the pointer
    /// under the pad.
    gravity: GravityFusion,
    /// `ORIENT`: the pointer's aim — the pad's nose, carried over the top.
    nose: NoseAim,
    /// The orientation `SET_MOTION_STICK_NEUTRAL` captured, as a rotation that
    /// takes the captured "down" back to straight down in JSM's frame.
    neutral: Option<glam::Quat>,
    /// How long the pad has been under the re-centre's floor.
    still: f32,
    /// The re-centre as the running config has it: (on, deg/s, secs), written by
    /// [`Motion::arm`] each tick before [`Motion::tick`].
    recenter: (bool, f32, f32),
}

/// Gravity for one tick, in JSM's frame, already normalised.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gravity {
    /// `ORIENT`: how fast the pad's nose is turning under the pointer —
    /// heading (right +) and elevation (up +), deg/s (`NoseAim`).
    pub orient: glam::Vec2,
    /// `ORIENT`: where the pad's nose points — heading (right +) and elevation
    /// (up +), in degrees, carried past ±90 over the top (`NoseAim`). The
    /// pointer's position: where the mode's mouse has been put.
    pub aim: glam::Vec2,
    pub v: Vec3,
    /// The pad as the node's pose output and the preview draw it: JSM's fused
    /// orientation (`GravityFusion::orientation`), body to world in the gyro's
    /// (forward, right, down) basis with the world's down along +Z - tilt and roll
    /// the accelerometer's, heading the gyro's. `eval.rs` publishes it canonical
    /// (forward, left, up), the way every orientation pin reads. The aim was stepped
    /// on this same pose, so the model, its nose, the dot and the pointer's mouse are
    /// one pose - which is the 3DOF module's shape, and the reason it has no drift.
    pub pose: glam::Quat,
    /// False until the filter has seen any accelerometer reading at all, so a pad
    /// with no accelerometer reads as "no idea which way is down" rather than as
    /// "perfectly flat" — the difference between a motion stick that does nothing
    /// and one that pushes itself to an edge.
    pub known: bool,
    /// This tick is the one the re-centre took the heading on: the aim's neutral
    /// moved, so whatever the shaping had spent off the old nose (`Aim::lead`) is
    /// spent on a line that no longer exists.
    pub recentered: bool,
}

impl Motion {
    /// Advance the gravity estimate. `accel` is the bus's raw accelerometer in its
    /// own basis, `None` when the pad reports none; `gyro_dps` the bus's gyro
    /// (roll, pitch, yaw) in degrees per second.
    pub fn tick(&mut self, accel: Option<Vec3>, gyro_dps: Vec3, dt: f32) -> Gravity {
        // Down in the gyro's (F, R, -U) basis; then into JSM's (R, U, F).
        let down = self.gravity.update(gyro_dps, accel, dt);
        // The pad as the library has it: the gyro's turns added up, tilt held to
        // gravity every sample. The pose the preview draws, the pose the aim is
        // stepped on, and the pose the node's `gyro_view_out` publishes — one and the
        // same, as in the 3DOF module, which is why its Orient pointer stays on the
        // nose and this one now does too.
        let pose = self.gravity.orientation();
        // The pointer IS the aim (`NoseAim`): the pad's turn about gravity -
        // World's own heading, right + - and the nose's own height, carried past
        // 90 over the top, added up. The mode sends where that aim moved this
        // tick, and the preview draws its dot and the pad itself from this same
        // pose, so they cannot part: a yaw at the pole circles, a pitch over the
        // top carries the pointer up and down the far side, and a figure-eight of
        // the wrist - roll and all - leaves the pointer on the nose, because the
        // pose it is measured on carries no tilt the accelerometer has not seen.
        // All that is left to settle is the gyro's own bias, which is what
        // `GYRO_AUTO_RECENTRE` is for.
        let (d_h, d_e, _) = self.nose.step(pose, gyro_dps, dt, None);
        // `GYRO_AUTO_RECENTRE`: the heading is the axis gravity cannot check, so
        // it is the one that drifts. A pad turned slower than the floor for long
        // enough has its heading retaken at the pose as it stands, and this tick
        // sends nothing — the pointer is a mouse, and a re-centre that steers it is
        // the desync the mode is here to end.
        let mut recentered = false;
        if self.recenter.0 && dt > 0.0 {
            if gyro_dps.length() <= self.recenter.1 {
                self.still += dt;
                if self.still >= self.recenter.2.max(0.0) {
                    self.recenter();
                    recentered = true;
                }
            } else {
                self.still = 0.0;
            }
        } else {
            self.still = 0.0;
        }
        let orient = if dt > 0.0 && !recentered {
            glam::Vec2::new(d_h, d_e) / dt
        } else {
            glam::Vec2::ZERO
        };
        // The pointer's position, beside its rate.
        let (h, p) = self.nose.aim();
        let aim = glam::Vec2::new(h, p);
        let Some(d) = down else {
            return Gravity { orient, aim, pose, recentered, ..Gravity::default() };
        };
        let mut v = Vec3::new(d.y, -d.z, d.x);
        if let Some(q) = self.neutral {
            v = q * v;
        }
        Gravity { orient, aim, v, pose, known: true, recentered }
    }

    /// Say what the running config wants from the re-centre — (on, deg/s floor,
    /// seconds) — once per tick before [`Motion::tick`]. Kept out of `tick`'s
    /// signature because the estimator and the aim live here while the settings are
    /// resolved out there, and a test that only wants the gravity estimate can
    /// leave the pair at its default: off.
    pub fn arm(&mut self, s: &Settings) {
        self.recenter = (s.auto_recenter, s.auto_recenter_speed, s.auto_recenter_secs);
    }

    /// Retake the aim's heading at the pose as it stands: the world frame turns
    /// about gravity until the nose faces forward, and the aim starts on the nose
    /// there — heading 0, elevation the nose's own height. Tilt and roll ride the
    /// accelerometer's word on gravity and stay as they are; the pointer is moved
    /// nowhere, because it is a mouse and what a re-centre buys is that the pad's
    /// turns from here read from there. The same thing the 3DOF module's Reset,
    /// auto-recentre and `SET_MOTION_STICK_NEUTRAL` do, and the same thing
    /// `SET_MOTION_STICK_NEUTRAL` does here (see `eval.rs`).
    pub fn recenter(&mut self) {
        // One pose, so one re-centre: the world frame turns about gravity until the
        // nose faces forward - the heading, the axis gravity can never measure and
        // the one this retakes - with the tilt and roll the accelerometer vouched for
        // untouched. The pose the preview draws and the aim rides are the same, so
        // that single turn is what puts the pointer back on the nose.
        self.gravity.reanchor_heading();
        // The aim starts on the nose there: heading 0, elevation the nose's own
        // height. The pointer is moved nowhere; what a re-centre buys is that the
        // pad's turns from here read from there.
        let n = self.gravity.orientation() * Vec3::X;
        self.nose.aim_at((-n.z).clamp(-1.0, 1.0).asin().to_degrees());
        self.still = 0.0;
    }

    /// A config reload, a Reset: the pad starts where it is held, facing forward,
    /// like the 3DOF module's pose does, and the aim starts on its nose. Gravity's
    /// answer - which way is down - is not what a Reset retakes, so it stays.
    pub fn reset_pose(&mut self) {
        self.gravity.reset_orientation();
        self.nose = NoseAim::default();
    }

    /// `SET_MOTION_STICK_NEUTRAL`: take however the pad is being held right now as
    /// the motion stick's centre. Stored as the rotation that carries the captured
    /// "down" back to straight down, so everything after is measured from there.
    pub fn set_neutral(&mut self, g: Gravity) {
        self.neutral = None;
        if !g.known {
            return;
        }
        let down = Vec3::new(0.0, -1.0, 0.0);
        // `from_rotation_arc` is undefined for exactly opposite vectors, and a pad
        // held perfectly upside down is a real thing to do.
        let q = if g.v.dot(down) < -0.999_9 {
            glam::Quat::from_axis_angle(Vec3::X, std::f32::consts::PI)
        } else {
            glam::Quat::from_rotation_arc(g.v.normalize(), down)
        };
        self.neutral = Some(q);
    }

    pub fn has_neutral(&self) -> bool { self.neutral.is_some() }
}

/// The motion stick, as a stick position. JSM builds it from how far gravity has
/// swung away from straight down: tilt the pad and the stick pushes the way it was
/// tilted, with a half-turn of tilt reaching full deflection.
pub fn motion_stick(g: Gravity, cfg: StickCfg) -> (f32, f32) {
    if !g.known {
        return (0.0, 0.0);
    }
    let (mut x, mut y) = (g.v.x, -g.v.z);
    // How far off straight down, as a fraction of a half turn: 0 flat, 0.5 on its
    // side, 1 upside down.
    let flat_len = (g.v.x * g.v.x + g.v.z * g.v.z).sqrt();
    let deflection = flat_len.atan2(-g.v.y) / std::f32::consts::PI;
    if flat_len > 0.0 {
        x *= deflection / flat_len;
        y *= deflection / flat_len;
    }
    if cfg.invert_x { x = -x; }
    if cfg.invert_y { y = -y; }
    (x, y)
}

/// The lean as a signed fraction of a half turn: + when the right grip drops, which
/// is the way the preview's arc leans right, and the very number `LEAN_LEFT` /
/// `LEAN_RIGHT` compare against — the picture and the buttons read one number, so they
/// cannot disagree. Which body axis counts as "to the side" depends on how the pad is
/// being held, so `CONTROLLER_ORIENTATION` picks it, the same setting the thumbsticks
/// use. `None` while which way is down is unknown.
pub fn lean_dir(g: Gravity, orientation: Orientation) -> Option<f32> {
    if !g.known {
        return None;
    }
    let len = g.v.length();
    if len <= 0.0 {
        return None;
    }
    let side = match orientation {
        Orientation::Forward => g.v.x,
        Orientation::Left => g.v.z,
        Orientation::Right => -g.v.z,
        Orientation::Backward => -g.v.x,
    };
    Some(side / len)
}

/// `LEAN_THRESHOLD`, in degrees of side tilt, as the fraction the buttons fire past —
/// and the fraction the preview puts its ticks at.
pub fn lean_threshold(s: &Settings) -> f32 {
    (s.lean_threshold * std::f32::consts::PI / 180.0).sin()
}

/// The lean buttons: `LEAN_LEFT` and `LEAN_RIGHT` fire once the pad is tilted past
/// `LEAN_THRESHOLD` degrees to one side.
pub fn lean(g: Gravity, s: &Settings, orientation: Orientation) -> (bool, bool) {
    let Some(dir) = lean_dir(g, orientation) else {
        return (false, false);
    };
    let threshold = lean_threshold(s);
    (dir < -threshold, dir > threshold)
}

/// One gyro reading in JSM's frame, as the spaces below want it.
#[derive(Clone, Copy, Debug, Default)]
pub struct JsmGyro {
    /// About the pad's right: pitch.
    pub x: f32,
    /// About the pad's up: yaw.
    pub y: f32,
    /// About the pad's forward: roll.
    pub z: f32,
}

/// `LOCAL_AXIS_OFFSET`: the gyro, re-measured against a neutral hold pitched
/// `offset_deg` from flat (positive = far edge raised). The pitch axis is the pad's
/// own either way, so pitch passes through; yaw becomes the turn about the
/// neutral's up and roll the turn about its forward.
///
/// A pad pitched nose-up by θ has its up at `(0, cos θ, sin θ)` in JSM's frame —
/// the negative of the gravity `(0, -cos θ, -sin θ)` it would read (see the table
/// at the top) — so this yaw is exactly what `WORLD_TURN` would measure with the
/// pad held still at that angle. The difference is that nothing here tracks the
/// pad: it is a fixed correction, which is what keeps `LOCAL` independent of
/// posture.
pub fn neutral_pitch(r: JsmGyro, offset_deg: f32) -> JsmGyro {
    if offset_deg == 0.0 {
        // Exactly stock `LOCAL`: no rounding from a rotation that does nothing.
        return r;
    }
    let (sin, cos) = offset_deg.to_radians().sin_cos();
    JsmGyro {
        x: r.x,
        y: r.y * cos + r.z * sin,
        z: r.z * cos - r.y * sin,
    }
}

/// `GYRO_SPACE = LOCAL`, finished: the two axes the masks picked, with a share of
/// roll mixed into the turn.
///
/// `gx`/`gy` are what `MOUSE_X_FROM_GYRO_AXIS` / `MOUSE_Y_FROM_GYRO_AXIS` selected
/// (JSM's convention: y counts DOWN the screen, flipped when the mouse is written).
/// `roll` is the pad's roll rate in JSM's frame, already taken about the neutral
/// hold ([`neutral_pitch`]).
///
/// **Roll** uses `ROLL_CONTRIBUTION` exactly as `YAW_PLUS_ROLL` does — same share,
/// same sign — so with the default axis picks `LOCAL` plus a roll share IS
/// `YAW_PLUS_ROLL`. What `LOCAL` adds is that it keeps working with any pick: the
/// share joins whichever axis is driving the turn rather than assuming yaw. This is
/// FlexInput's extension; the fork only honours the setting in its own space.
pub fn local_space(gx: f32, gy: f32, roll: f32, roll_contribution: f32) -> (f32, f32) {
    (gx - roll * roll_contribution / 100.0, gy)
}

/// Turn a gyro reading into the two mouse axes, for a space measured against
/// gravity. Returns `(mouse_x, mouse_y)` in degrees per second, JSM's own sign
/// convention (y counts down the screen).
///
/// The shape of all four is the same: work out which way "turning" or "leaning"
/// points right now given where down is, and take the gyro's component along it.
/// That is what makes them hold up when the pad is not being held flat.
pub fn gravity_space(space: Space, g: Gravity, r: JsmGyro) -> (f32, f32) {
    let grav = if g.known && g.v.length() > 0.0 { g.v.normalize() } else { Vec3::ZERO };

    // How much to trust a pitch axis worked out from gravity. Held on its side —
    // neither flat nor upright — the estimate is nearly meaningless, so JSM fades
    // these outputs out rather than letting them flail.
    let flatness = grav.y.abs();
    let upness = grav.z.abs();
    let trust = ((flatness.max(upness) - 0.125) / 0.125).clamp(0.0, 1.0);

    // The pad's own pitch axis (JSM's X) with the part along gravity taken out:
    // what is left is "pitch as the world sees it".
    let along = grav.x;
    let pitch_axis = Vec3::new(1.0 - grav.x * along, -grav.y * along, -grav.z * along);
    let pitch_axis = if pitch_axis.length_squared() > 0.0 {
        Some(pitch_axis.normalize())
    } else {
        None
    };
    // World roll is what is left over: perpendicular to both gravity and pitch.
    let roll_axis = pitch_axis.and_then(|p| {
        let r = p.cross(grav);
        (r.length_squared() > 0.0).then(|| r.normalize())
    });
    let gyro = Vec3::new(r.x, r.y, r.z);
    // The amount of turn the pad could possibly be doing about anything but its
    // own pitch axis — the ceiling JSM clamps a relaxed estimate to.
    let off_pitch = (r.y * r.y + r.z * r.z).sqrt();

    let (mut mx, mut my) = (0.0, 0.0);
    match space {
        // Handled in `aim.rs`; nothing here.
        Space::Local | Space::YawPlusRoll => {}
        Space::PlayerTurn | Space::PlayerLean => {
            // Player spaces keep pitch as the pad's own, which is what makes them
            // feel direct: only the horizontal half is re-referenced.
            my = -r.x;
            if space == Space::PlayerTurn {
                // Turning about gravity, from the two axes that can contribute.
                let yaw = grav.y * r.y + grav.z * r.z;
                // Relaxed by a 60 degree buffer, so a turn still counts when the
                // pad is not held squarely — but never more than it could be.
                mx = yaw.signum() * (yaw.abs() * 2.0).min(off_pitch);
            } else if let Some(roll) = roll_axis {
                let world_roll = roll.y * r.y + roll.z * r.z;
                // A 45 degree buffer here: a lean is a smaller gesture.
                mx = world_roll.signum() * (world_roll.abs() * 1.41).min(off_pitch);
                mx *= trust;
            }
        }
        Space::Orient => {
            // The camera kept with the gravity estimate (`Motion::tick`); mouse y
            // counts down.
            mx = g.orient.x;
            my = -g.orient.y;
        }
        Space::WorldTurn | Space::WorldLean => {
            if let Some(pitch) = pitch_axis {
                my = -pitch.dot(gyro) * trust;
            }
            if space == Space::WorldTurn {
                mx = grav.dot(gyro);
            } else if let Some(roll) = roll_axis {
                mx = roll.dot(gyro) * trust;
            }
        }
    }
    (mx, my)
}

/// `LEFT_STEER_X` / `RIGHT_STEER_X`: how far the pad is leaned becomes a push
/// along a virtual stick's X, so tilting it steers like a wheel. Returns the sign
/// and a 0..1 reach for `pad.rs` to place in the game's live band; `None` when
/// which way is down isn't known yet.
///
/// Its range is a whole half-turn, not the 90 degrees `ANGLE_TO_AXIS` uses, and
/// `MOTION_DEADZONE_OUTER`'s default of 135 degrees is what makes that usable: it
/// reaches full lock well before the pad is upside down. Past straight up the
/// angle is folded back (`180 - angle`), so carrying on past vertical keeps
/// steering the same way instead of unwinding.
pub fn steer(
    g: Gravity,
    orientation: Orientation,
    inner_dz_deg: f32,
    outer_dz_deg: f32,
    stick_power: f32,
) -> Option<(f32, f32)> {
    if !g.known {
        return None;
    }
    let len = g.v.length();
    if len <= 0.0 {
        return None;
    }
    let side = match orientation {
        Orientation::Forward => g.v.x,
        Orientation::Left => g.v.z,
        Orientation::Right => -g.v.z,
        Orientation::Backward => -g.v.x,
    };
    let dir = (side / len).clamp(-1.0, 1.0);
    let angle = dir.asin().to_degrees();
    let sign = if angle < 0.0 { -1.0 } else { 1.0 };
    let mut abs = angle.abs();
    // Gravity pointing up the pad's own up-axis means it has gone past vertical.
    if g.v.y > 0.0 {
        abs = 180.0 - abs;
    }
    let span = 180.0 - outer_dz_deg - inner_dz_deg;
    let reach = if span > 0.0 {
        ((abs - inner_dz_deg) / span).clamp(0.0, 1.0)
    } else if abs > inner_dz_deg {
        1.0
    } else {
        0.0
    };
    Some((sign, reach.powf(stick_power)))
}
