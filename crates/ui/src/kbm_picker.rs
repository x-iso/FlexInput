//! Gamepad-navigable virtual keyboard / mouse / gamepad picker.
//!
//! Opened from a mapping card's "Choose…" button — the alternative to Learn on
//! either side of a mapping. Renders a keyboard-shaped grid of icons in a modal
//! window; the user navigates cells with the left stick / D-pad, presses South
//! to append the focused pin to the chord being built, North to reset that
//! chord, and East to close. This lets a controller-only user assign
//! keyboard/mouse outputs without a physical keyboard or mouse — and pick an
//! input (a button, a stick direction, the pad's motion) without pressing it.
//!
//! A session picks for one [`PickStage`] at a time. Choosing an INPUT greys
//! what can only be an output (keys, mouse, macros); choosing an OUTPUT greys
//! what can only be an input (the IMU, the touchpad's click zones).
//!
//! The picker is driven entirely from the top-level nav driver (`app.rs`), NOT
//! from inside a pinned body — pinned remapper bodies render in a child
//! TSTransform layer where painting/relocking the egui ctx deadlocks epaint.
//!
//! ## Layout model
//!
//! Cells carry explicit `(x, y)` grid positions (in key units, 1.0 = a standard
//! key) so the picker can lay out a real keyboard shape with SEPARATE clusters:
//! the main alpha block on the left, the nav cluster (Ins/Del/Home/End/PgUp/
//! PgDn) to its upper right, the arrow keys below that in the traditional
//! inverted-T, and the mouse cluster further right. A row index isn't enough to
//! express side-by-side clusters, so navigation is spatial (nearest cell in the
//! pressed direction) rather than row/col stepping.

/// One key cell: the output pin id it appends, its grid position `(x, y)` in
/// key units (origin top-left), and its width (1.0 = a standard key). Height is
/// always one unit.
#[derive(Clone, Copy)]
pub struct KbmCell {
    pub pin: &'static str,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    /// When true, the cell only applies to mappings whose captured INPUT is
    /// analog (stick / trigger). The picker greys it out and ignores activation
    /// otherwise. Used by the touchpad swipe bindings.
    pub analog_only: bool,
}

const fn c(pin: &'static str, x: f32, y: f32) -> KbmCell {
    KbmCell { pin, x, y, width: 1.0, analog_only: false }
}
const fn cw(pin: &'static str, x: f32, y: f32, width: f32) -> KbmCell {
    KbmCell { pin, x, y, width, analog_only: false }
}
/// Analog-only cell (width 1).
const fn ca(pin: &'static str, x: f32, y: f32) -> KbmCell {
    KbmCell { pin, x, y, width: 1.0, analog_only: true }
}

// Cluster x-origins. The main block spans x≈0..15. The nav cluster sits just
// right of it, the mouse cluster further right again.
const NAV_X: f32 = 15.5; // Insert/Home/PgUp column start
const MOUSE_X: f32 = 19.5; // mouse cluster column start
const ANALOG_OUT_X: f32 = 23.5; // the analog rate OUT column, right of the mouse cluster

/// The full keyboard + mouse layout as absolutely-positioned cells. Pin ids
/// match `remapper_icons::pin_svg` so every cell resolves to an SVG icon.
pub const KBM_LAYOUT: &[KbmCell] = &[
    // ── Function row (y=0) ────────────────────────────────────────────────
    c("key_escape", 0.0, 0.0),
    c("key_f1", 1.0, 0.0), c("key_f2", 2.0, 0.0), c("key_f3", 3.0, 0.0), c("key_f4", 4.0, 0.0),
    c("key_f5", 5.0, 0.0), c("key_f6", 6.0, 0.0), c("key_f7", 7.0, 0.0), c("key_f8", 8.0, 0.0),
    c("key_f9", 9.0, 0.0), c("key_f10", 10.0, 0.0), c("key_f11", 11.0, 0.0), c("key_f12", 12.0, 0.0),

    // ── Number row (y=1) ──────────────────────────────────────────────────
    c("key_backtick", 0.0, 1.0),
    c("key_num1", 1.0, 1.0), c("key_num2", 2.0, 1.0), c("key_num3", 3.0, 1.0),
    c("key_num4", 4.0, 1.0), c("key_num5", 5.0, 1.0), c("key_num6", 6.0, 1.0),
    c("key_num7", 7.0, 1.0), c("key_num8", 8.0, 1.0), c("key_num9", 9.0, 1.0),
    c("key_num0", 10.0, 1.0), c("key_minus", 11.0, 1.0), c("key_equals", 12.0, 1.0),
    cw("key_backspace", 13.0, 1.0, 2.0),

    // ── Top letter row (y=2) ──────────────────────────────────────────────
    cw("key_tab", 0.0, 2.0, 1.5),
    c("key_q", 1.5, 2.0), c("key_w", 2.5, 2.0), c("key_e", 3.5, 2.0), c("key_r", 4.5, 2.0),
    c("key_t", 5.5, 2.0), c("key_y", 6.5, 2.0), c("key_u", 7.5, 2.0), c("key_i", 8.5, 2.0),
    c("key_o", 9.5, 2.0), c("key_p", 10.5, 2.0),
    c("key_openbracket", 11.5, 2.0), c("key_closebracket", 12.5, 2.0),
    cw("key_backslash", 13.5, 2.0, 1.5),

    // ── Home row (y=3) ────────────────────────────────────────────────────
    cw("key_capslock", 0.0, 3.0, 1.75),
    c("key_a", 1.75, 3.0), c("key_s", 2.75, 3.0), c("key_d", 3.75, 3.0), c("key_f", 4.75, 3.0),
    c("key_g", 5.75, 3.0), c("key_h", 6.75, 3.0), c("key_j", 7.75, 3.0), c("key_k", 8.75, 3.0),
    c("key_l", 9.75, 3.0), c("key_semicolon", 10.75, 3.0), c("key_quote", 11.75, 3.0),
    cw("key_enter", 12.75, 3.0, 2.25),

    // ── Bottom letter row (y=4) ───────────────────────────────────────────
    cw("key_lshift", 0.0, 4.0, 2.25),
    c("key_z", 2.25, 4.0), c("key_x", 3.25, 4.0), c("key_c", 4.25, 4.0), c("key_v", 5.25, 4.0),
    c("key_b", 6.25, 4.0), c("key_n", 7.25, 4.0), c("key_m", 8.25, 4.0),
    c("key_comma", 9.25, 4.0), c("key_period", 10.25, 4.0), c("key_slash", 11.25, 4.0),
    cw("key_rshift", 12.25, 4.0, 2.75),

    // ── Modifier / space row (y=5) ────────────────────────────────────────
    cw("key_lctrl", 0.0, 5.0, 1.5), cw("key_lwin", 1.5, 5.0, 1.25),
    cw("key_lalt", 2.75, 5.0, 1.25),
    cw("key_space", 4.0, 5.0, 6.0),
    cw("key_ralt", 10.0, 5.0, 1.25), cw("key_rctrl", 11.25, 5.0, 1.5),

    // ── Nav cluster (right of the main block) ─────────────────────────────
    // System row (aligned with the function row): PrintScreen / Pause-Break,
    // mirroring where PrtSc/ScrLk/Pause sit above the nav cluster on a real
    // keyboard.
    c("key_printscreen", NAV_X, 0.0), c("key_pause", NAV_X + 1.0, 0.0),
    // Top row: Insert / Home / Page Up.
    c("key_insert", NAV_X, 1.0), c("key_home", NAV_X + 1.0, 1.0), c("key_pageup", NAV_X + 2.0, 1.0),
    // Bottom row: Delete / End / Page Down.
    c("key_delete", NAV_X, 2.0), c("key_end", NAV_X + 1.0, 2.0), c("key_pagedown", NAV_X + 2.0, 2.0),

    // ── Arrow keys (inverted-T, below the nav cluster) ────────────────────
    c("key_arrowup", NAV_X + 1.0, 4.0),
    c("key_arrowleft", NAV_X, 5.0), c("key_arrowdown", NAV_X + 1.0, 5.0), c("key_arrowright", NAV_X + 2.0, 5.0),

    // ── Mouse cluster (further right) ─────────────────────────────────────
    c("mouse_left", MOUSE_X, 1.0), c("mouse_middle", MOUSE_X + 1.0, 1.0), c("mouse_right", MOUSE_X + 2.0, 1.0),
    c("mouse_back", MOUSE_X, 2.0), c("mouse_forward", MOUSE_X + 1.0, 2.0),
    // Scroll directions arranged like a d-pad: up on top, left/down/right below.
    c("scroll_up", MOUSE_X + 1.0, 3.0),
    c("scroll_left", MOUSE_X, 4.0), c("scroll_down", MOUSE_X + 1.0, 4.0), c("scroll_right", MOUSE_X + 2.0, 4.0),

    // ── Media row (top right, where a keyboard has them) ──────────────────
    // `flexinput_core::media::MEDIA_KEYS` order: transport, then volume.
    c("media_prev_track", MOUSE_X, 0.0), c("media_play_pause", MOUSE_X + 1.0, 0.0),
    c("media_next_track", MOUSE_X + 2.0, 0.0), c("media_stop", MOUSE_X + 3.0, 0.0),
    c("media_mute", MOUSE_X + 4.0, 0.0), c("media_volume_down", MOUSE_X + 5.0, 0.0),
    c("media_volume_up", MOUSE_X + 6.0, 0.0),
];

/// The analog rate OUT column, right of the mouse cluster, on every board: one
/// analog input driving a POINTER VELOCITY or a WHEEL RATE — what a trackpad
/// swipe becomes when it aims a cursor or scrolls a page, and a stick direction
/// or a trigger likewise. Marked analog-only, so they grey out on a card with no
/// analog input to take the magnitude from; the pin itself is a rate, so the
/// card takes the Analog mode and its value is how far and which way.
///
/// Touch Zones' variant adds the `mouse` XY cell as well: a zone has a
/// two-dimensional deflection to put in a Vec2, a card's single input does not —
/// that one gets its two axes as the two cells above.
const RATE_OUT_CELLS: &[KbmCell] = &[
    ca("mouse_x", ANALOG_OUT_X, 1.0), ca("mouse_y", ANALOG_OUT_X + 1.0, 1.0),
    ca("scroll_y", ANALOG_OUT_X, 2.0), ca("scroll_x", ANALOG_OUT_X + 1.0, 2.0),
    ca("trackpad_scroll_y", ANALOG_OUT_X, 3.0), ca("trackpad_scroll_x", ANALOG_OUT_X + 1.0, 3.0),
];

/// An owned picker cell — the static [`KBM_LAYOUT`] plus the current patch's
/// dynamic macro ports resolve into these. `macro_meta` carries the port's
/// display entry only for macro cells (their pin ids aren't in the KBM icon
/// set, so the renderer needs the name/icon/custom-SVG alongside).
#[derive(Clone)]
pub struct PickerCell {
    pub pin: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub analog_only: bool,
    pub macro_meta: Option<crate::macro_icons::MacroDisplayEntry>,
}

impl From<&KbmCell> for PickerCell {
    fn from(c: &KbmCell) -> Self {
        PickerCell {
            pin: c.pin.to_string(),
            x: c.x,
            y: c.y,
            width: c.width,
            analog_only: c.analog_only,
            macro_meta: None,
        }
    }
}

/// Which side of a mapping a picker session fills.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickStage {
    /// What triggers the mapping.
    Input,
    /// What it sends.
    #[default]
    Output,
}

/// Can `pin` sit on this side of a mapping?
///
/// Keys, the mouse, macro ports and menu targets are only ever sent, and the
/// touchpad's swipes only ever driven; the IMU and the touchpad's CLICK zones
/// are only ever read. Everything else — pad buttons, stick directions, whole
/// sticks, triggers, touch zones — works both ways.
pub fn stage_allows(stage: PickStage, pin: &str) -> bool {
    let input_only = flexinput_core::imu::is_imu_pin(pin)
        || CLICK_ZONES.contains(&pin)
        || flexinput_core::automap::TOUCH_PRESSURE_PINS.contains(&pin)
        // A pad's own swipe: a gesture its thumb makes, never something a patch
        // drives. (The touchpad's analog swipe OUT is the other way round.)
        || flexinput_core::touchzones::is_swipe_pin(pin)
        || flexinput_core::touchzones::is_swipe_axis_pin(pin)
        // A Touch Zones zone's gesture: what sets the zone off.
        || is_tz_gesture(pin)
        || pin == OPTICAL_CONTACT;
    let output_only = pin.starts_with("key_")
        || flexinput_core::media::is_media_pin(pin)
        || flexinput_core::flick::is_flick_pin(pin)
        || pin == flexinput_core::imu::ORIENT_NEUTRAL_PIN
        || pin == flexinput_core::imu::GYRO_CAL_PIN
        // Native Gyro Suppress, held and latched: what a card sends to mute the
        // pad's motion downstream, never a state to read.
        || pin == flexinput_core::imu::GYRO_SUPPRESS_PIN
        || pin == flexinput_core::imu::GYRO_SUPPRESS_TOGGLE_PIN
        || pin.starts_with("mouse")
        || pin.starts_with("scroll_")
        || matches!(pin, "touch_swipe_x" | "touch_swipe_y"
            // The smooth-scroll channel: a rate sent, never a state read.
            | "trackpad_scroll_x" | "trackpad_scroll_y")
        || flexinput_core::macros::parse_macro_pin(pin).is_some()
        || flexinput_core::menu::parse_target_pin(pin).is_some()
        || flexinput_core::layers::parse_layer_pin(pin).is_some();
    match stage {
        PickStage::Input => !output_only,
        PickStage::Output => !input_only,
    }
}

/// The MIDI tab's message (`None` while it's unfinished - a SysEx without its bytes) as a
/// pin for `stage`, or why it can't go there: an output names one channel and is something
/// that can be sent; an input can listen on any channel.
pub fn midi_tab_pin(pin: Option<flexinput_core::midi::MidiPin>, stage: PickStage) -> Result<String, &'static str> {
    let pin = pin.ok_or("Finish the message first (a SysEx needs F0 … F7).")?;
    if stage == PickStage::Output && !pin.is_output_capable() {
        return Err("An output names one channel, and is a message that can be sent.");
    }
    Ok(pin.to_id())
}

/// The touchpad clicked in a zone, or anywhere — inputs only.
const CLICK_ZONES: [&str; 4] = ["touchpad_left", "touchpad_center", "touchpad_right", "touchpad_any"];

// Everything a pad has sits in one row under the keyboard and mouse, from the
// left: the gamepad's buttons, its sticks with the touchpad under them, then
// its motion. Every block keeps to the gamepad's row grid — the lower blocks
// start on its fifth row, the fourth left for their captions. The macro
// cluster grows below that row.
const PAD_ROW_Y: f32 = 6.6;
const PAD_X: f32 = 0.0;
const PAD_Y: f32 = PAD_ROW_Y;

/// The gamepad, as a shape you can find a button on without reading it.
///
/// On every board: JSM names its buttons on either side of a line, and a
/// mapping card can take one as its input or send one as its output — the same
/// buttons its Learn would capture by pressing them.
pub const PAD_LAYOUT: &[KbmCell] = &[
    // Triggers above bumpers, the way they sit under your fingers.
    c("left_trigger", PAD_X, PAD_Y), c("right_trigger", PAD_X + 6.0, PAD_Y),
    c("btn_lb", PAD_X, PAD_Y + 1.0), c("btn_rb", PAD_X + 6.0, PAD_Y + 1.0),
    // Back / guide / start across the middle.
    c("btn_back", PAD_X + 2.0, PAD_Y + 1.0),
    c("btn_guide", PAD_X + 3.0, PAD_Y + 1.0),
    c("btn_start", PAD_X + 4.0, PAD_Y + 1.0),
    // D-pad as a plus on the left, face buttons as a diamond on the right.
    c("dpad_up", PAD_X + 1.0, PAD_Y + 2.0), c("btn_north", PAD_X + 5.0, PAD_Y + 2.0),
    c("dpad_left", PAD_X, PAD_Y + 3.0), c("dpad_right", PAD_X + 2.0, PAD_Y + 3.0),
    c("btn_west", PAD_X + 4.0, PAD_Y + 3.0), c("btn_east", PAD_X + 6.0, PAD_Y + 3.0),
    c("dpad_down", PAD_X + 1.0, PAD_Y + 4.0), c("btn_south", PAD_X + 5.0, PAD_Y + 4.0),
    // (The stick clicks sit in the middle of their sticks: STICK_CLICKS.)
    // The rear paddles, in the pairs a hand finds them in. JSM calls them after
    // the JoyCon rail buttons that sit in the same place (LSL / LSR / RSL / RSR).
    c("btn_paddle_l1", PAD_X, PAD_Y + 5.0), c("btn_paddle_l2", PAD_X + 1.0, PAD_Y + 5.0),
    c("btn_paddle_r1", PAD_X + 5.0, PAD_Y + 5.0), c("btn_paddle_r2", PAD_X + 6.0, PAD_Y + 5.0),
    // Capture / Share, and the extra buttons a pad may carry. JSM's CAPTURE is
    // one name for "touchpad click or Capture" (its own words), so this cell and
    // the touchpad's click cell both write it — as they should, since a config
    // written on one pad has to run on the other.
    c("btn_capture", PAD_X, PAD_Y + 6.0),
    c("btn_misc1", PAD_X + 1.0, PAD_Y + 6.0), c("btn_misc2", PAD_X + 2.0, PAD_Y + 6.0),
    c("btn_misc3", PAD_X + 3.0, PAD_Y + 6.0), c("btn_misc4", PAD_X + 4.0, PAD_Y + 6.0),
    c("btn_misc5", PAD_X + 5.0, PAD_Y + 6.0), c("btn_misc6", PAD_X + 6.0, PAD_Y + 6.0),
];

/// Where the gamepad cluster's caption goes, in grid units.
pub fn pad_caption_at() -> (f32, f32) {
    (PAD_X, PAD_Y - 0.42)
}

/// Is this one of the gamepad cluster's cells?
///
/// Used to draw it with a pad skin rather than the keyboard one: the dialect
/// of the side being chosen on a mapping card, and the Xbox one for JSM, whose
/// names are the `X_` family — a board that shows a ✕ while writing `X_A`
/// reads as a mistake.
pub fn is_pad_cell(pin: &str) -> bool {
    PAD_LAYOUT.iter().chain(STICK_CLICKS).chain(STICK_LAYOUT).chain(WHOLE_STICKS)
        .chain(STEAM_PAD_LAYOUT).any(|c| c.pin == pin)
}

/// A few characters under a cell whose glyph it shares with another: the
/// touchpad's touch and click zones are drawn alike, and so are a Steam
/// Controller's two pads (`steam`), told apart by the letter on them.
pub fn cell_caption(pin: &str, steam: bool) -> Option<&'static str> {
    Some(match pin {
        "touch_left" | "touch_center" | "touch_right" | "tz_touch" => "touch",
        "touchpad_left" | "touchpad_center" | "touchpad_right" | "btn_touchpad" | "tz_click" => "click",
        "touchpad_any" => "any",
        "touch1_active" | "touch2_active" if steam => "touch",
        "btn_touchpad2" if steam => "click",
        // Each pad's own swipe — which way it went, and which way off its centre
        // it is being pushed — told apart the same way its touch and click are.
        _ if steam && flexinput_core::touchzones::swipe_field(pin) == Some(0) => "pad L",
        _ if steam && flexinput_core::touchzones::swipe_field(pin) == Some(1) => "pad R",
        _ => return None,
    })
}

const STICKS_X: f32 = PAD_X + 8.0;
const STICKS_Y: f32 = PAD_ROW_Y;
const TOUCHPAD_X: f32 = STICKS_X;
const TOUCHPAD_Y: f32 = PAD_ROW_Y + 4.0;
const GYRO_X: f32 = STICKS_X + 8.0;
const GYRO_Y: f32 = PAD_ROW_Y;
/// The Accel block sits beside the Gyro block, Tilt under it.
const ACCEL_X: f32 = GYRO_X + 4.0;
const TILT_Y: f32 = PAD_ROW_Y + 4.0;
/// Set Neutral Forward, Calibrate Gyro and the two Native Gyro Suppress, under
/// the motion cluster: outputs, so they are on every mapping card's board,
/// motion inputs or not.
const ORIENT_X: f32 = ACCEL_X;
const ORIENT_Y: f32 = TILT_Y + 2.0;

/// The Joy-Con 2's optical sensor touching something — a surface, or a finger
/// over it. Input only, and only ever CHOSEN: Learn can't take it, since a pad
/// resting on a desk holds it on forever and Learn latches when all is let go.
/// Sits beside Tilt, under Accel.
pub const OPTICAL_CONTACT: &str = "optical_contact";

/// The touchpad (DualSense / DualShock): its touch zones; its click, the
/// DualSense mic button and the analog swipes — only usable when an analog
/// input is captured. Hidden in Touch Zones' variant: a touchpad can't remap
/// to itself. (Its click ZONES, inputs only, are added on a third row by
/// [`picker_cells`] when the board offers inputs.)
pub const TOUCHPAD_LAYOUT: &[KbmCell] = &[
    c("touch_left", TOUCHPAD_X, TOUCHPAD_Y),
    c("touch_center", TOUCHPAD_X + 1.0, TOUCHPAD_Y),
    c("touch_right", TOUCHPAD_X + 2.0, TOUCHPAD_Y),
    c("btn_touchpad", TOUCHPAD_X, TOUCHPAD_Y + 1.0),
    c("btn_mute", TOUCHPAD_X + 1.0, TOUCHPAD_Y + 1.0),
    ca("touch_swipe_x", TOUCHPAD_X + 2.0, TOUCHPAD_Y + 1.0),
    ca("touch_swipe_y", TOUCHPAD_X + 3.0, TOUCHPAD_Y + 1.0),
];

/// A Steam Controller's two trackpads, each touched and clicked: left then
/// right; and under them the swipe of each pad, four directions apiece, with the
/// pad's own area made bipolar beside them — which way off its centre the thumb
/// sits and how far. A click reads as a button, or in the Analog press mode as
/// how hard the pad is pressed, as a trigger does. A swipe is the gesture a thumb
/// makes on that pad: chosen here rather than learned, since Learn captures a
/// held button and a swipe is a movement. The directions answer which way it
/// went; the bipolar cells answer which way it is being pushed, which is what
/// drives a cursor or a wheel — and, like a stick, they count from half the pad
/// out unless the card is given a threshold.
pub const STEAM_TOUCHPADS: &[KbmCell] = &[
    c("touch1_active", TOUCHPAD_X, TOUCHPAD_Y),
    c("btn_touchpad", TOUCHPAD_X + 1.0, TOUCHPAD_Y),
    c("touch2_active", TOUCHPAD_X + 2.0, TOUCHPAD_Y),
    c("btn_touchpad2", TOUCHPAD_X + 3.0, TOUCHPAD_Y),
    // The left pad's swipe, then the right's: what each pad does with a finger
    // that travels — which way it flicked, then which way off its centre it is
    // being pushed and how far.
    c("touch1_swipe_up", TOUCHPAD_X, TOUCHPAD_Y + 1.0),
    c("touch1_swipe_down", TOUCHPAD_X + 1.0, TOUCHPAD_Y + 1.0),
    c("touch1_swipe_left", TOUCHPAD_X + 2.0, TOUCHPAD_Y + 1.0),
    c("touch1_swipe_right", TOUCHPAD_X + 3.0, TOUCHPAD_Y + 1.0),
    c("touch1_swipe_x", TOUCHPAD_X + 4.0, TOUCHPAD_Y + 1.0),
    c("touch1_swipe_y", TOUCHPAD_X + 5.0, TOUCHPAD_Y + 1.0),
    c("touch2_swipe_up", TOUCHPAD_X, TOUCHPAD_Y + 2.0),
    c("touch2_swipe_down", TOUCHPAD_X + 1.0, TOUCHPAD_Y + 2.0),
    c("touch2_swipe_left", TOUCHPAD_X + 2.0, TOUCHPAD_Y + 2.0),
    c("touch2_swipe_right", TOUCHPAD_X + 3.0, TOUCHPAD_Y + 2.0),
    c("touch2_swipe_x", TOUCHPAD_X + 4.0, TOUCHPAD_Y + 2.0),
    c("touch2_swipe_y", TOUCHPAD_X + 5.0, TOUCHPAD_Y + 2.0),
    // The analog swipe OUT, as on every other board: driving a virtual pad's
    // finger, which is how a pad gets turned into a mouse.
    ca("touch_swipe_x", TOUCHPAD_X, TOUCHPAD_Y + 3.0),
    ca("touch_swipe_y", TOUCHPAD_X + 1.0, TOUCHPAD_Y + 3.0),
];

/// A Steam Controller's own controls, in the cells its Misc slots take on every
/// other pad's board: the two stick caps and the two grips. Its Capture — the
/// three-dot button — is the Capture cell the row already has, and its two pad
/// clicks sit with its pads (`STEAM_TOUCHPADS`), where the pad has them.
pub const STEAM_PAD_LAYOUT: &[KbmCell] = &[
    c("btn_cap_l", PAD_X + 1.0, PAD_Y + 6.0),
    c("btn_cap_r", PAD_X + 2.0, PAD_Y + 6.0),
    c("btn_grip_l", PAD_X + 3.0, PAD_Y + 6.0),
    c("btn_grip_r", PAD_X + 4.0, PAD_Y + 6.0),
];

/// Is this one of the touchpad cluster's cells, on any pad? Drawn in the pad's
/// dialect, like the gamepad's.
pub fn is_touchpad_cell(pin: &str) -> bool {
    TOUCHPAD_LAYOUT.iter().chain(STEAM_TOUCHPADS).any(|c| c.pin == pin)
        || CLICK_ZONES.contains(&pin)
        // A zone's gestures are these same gestures, on these same pads: the board,
        // a card's gesture chip and the preview bar all draw them in the pad's
        // dialect, so a Steam Controller shows its square pads and a DualSense its
        // wide bar — the tokens name the gesture, not a pad's shape.
        || is_tz_gesture(pin)
}

/// Every cell drawn in the PAD's dialect rather than the keyboard's: the
/// gamepad cluster, the touchpad cluster and the sticks. The board and a pick's
/// chip in the picker's preview bar both ask this one question, so a cell never
/// wears the pad's glyphs in one place and the keyboard's in the other — which
/// is how a Steam Controller's swipes lost, in the preview bar alone, both their
/// square-pad art and the letter saying which pad was swiped.
pub fn is_pad_dialect_cell(pin: &str) -> bool {
    is_pad_cell(pin) || is_touchpad_cell(pin)
}

/// Both sticks' directions, each as a plus — an input to remap, or a stick to
/// push. Not on JSM's board: its stick directions are settings, not buttons.
pub const STICK_LAYOUT: &[KbmCell] = &[
    c("left_stick_up", STICKS_X + 1.0, STICKS_Y),
    c("left_stick_left", STICKS_X, STICKS_Y + 1.0),
    c("left_stick_right", STICKS_X + 2.0, STICKS_Y + 1.0),
    c("left_stick_down", STICKS_X + 1.0, STICKS_Y + 2.0),
    c("right_stick_up", STICKS_X + 5.0, STICKS_Y),
    c("right_stick_left", STICKS_X + 4.0, STICKS_Y + 1.0),
    c("right_stick_right", STICKS_X + 6.0, STICKS_Y + 1.0),
    c("right_stick_down", STICKS_X + 5.0, STICKS_Y + 2.0),
];

/// The stick clicks, each in the middle of its stick's plus. Part of the
/// gamepad (every board with one has them — JSM's too), drawn with the sticks.
pub const STICK_CLICKS: &[KbmCell] = &[
    c("btn_ls", STICKS_X + 1.0, STICKS_Y + 1.0),
    c("btn_rs", STICKS_X + 5.0, STICKS_Y + 1.0),
];

/// Each whole stick, in its plus's outer bottom corner: a stick read or driven
/// as one position. Analog-only — as an output it needs an analog input to
/// take the position from.
pub const WHOLE_STICKS: &[KbmCell] = &[
    ca("left_stick", STICKS_X, STICKS_Y + 2.0),
    ca("right_stick", STICKS_X + 6.0, STICKS_Y + 2.0),
];

/// What the board is showing, besides the keyboard and mouse it always does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PickerLayout {
    /// Touch Zones / Menu / Area: the touchpad cluster gives way to analog
    /// outputs (a touchpad can't remap to itself).
    pub tz: bool,
    /// The gamepad's buttons.
    pub pad: bool,
    /// The sticks' directions.
    pub sticks: bool,
    /// The whole sticks (Remapper inputs; Remapper and Touch Zones outputs).
    pub whole_sticks: bool,
    /// What only a Remapper's INPUT can be: the pad's motion, and the
    /// touchpad's click zones.
    pub inputs: bool,
    /// Set Neutral Forward, Calibrate Gyro and the two Native Gyro Suppress —
    /// a mapping card's outputs; nothing JSM can name.
    pub orient: bool,
    /// The bound flicks: a mapping card's outputs, on a tab with an RWS Aim set
    /// to take them.
    pub flick: bool,
    /// The side being chosen is a Steam Controller: the touchpad cluster is its
    /// two trackpads ([`STEAM_TOUCHPADS`]), and the right one's click, which the
    /// bus calls Misc 2, sits there rather than with the Misc buttons.
    pub steam: bool,
    /// A Touch Zones zone's trigger: the gestures a finger makes on a zone
    /// ([`TZ_GESTURES`]) and nothing else. Which pad or finger made it doesn't
    /// matter: the zone is the where, the gesture the what.
    pub gestures: bool,
}

/// What sets a Touch Zones zone off: a touch, a click, or a swipe one of four ways — on
/// whichever pad, by whichever finger. The board a zone's trigger is chosen from.
pub const TZ_GESTURES: &[KbmCell] = &[
    c("tz_touch", 0.0, PAD_ROW_Y),
    c("tz_click", 1.0, PAD_ROW_Y),
    c("tz_swipe_up", 3.0, PAD_ROW_Y),
    c("tz_swipe_down", 4.0, PAD_ROW_Y),
    c("tz_swipe_left", 5.0, PAD_ROW_Y),
    c("tz_swipe_right", 6.0, PAD_ROW_Y),
];

/// Is `pin` one of a Touch Zones zone's gestures ([`TZ_GESTURES`])?
pub fn is_tz_gesture(pin: &str) -> bool {
    TZ_GESTURES.iter().any(|c| c.pin == pin)
}

/// Where the flick cells sit. The mouse's is under the mouse cluster, wide enough
/// to say what it is; the stick's in the inner corner of the right stick's plus.
const FLICK_MOUSE_AT: (f32, f32, f32) = (MOUSE_X, 5.0, 2.0);
const FLICK_STICK_AT: (f32, f32) = (STICKS_X + 4.0, STICKS_Y + 2.0);

/// The cell a bound flick is picked from. Its pin is the flick it starts as;
/// a card's list then edits the turn and the time.
fn flick_cell(via: flexinput_core::flick::FlickVia, x: f32, y: f32, width: f32) -> PickerCell {
    PickerCell {
        pin: flexinput_core::flick::FlickPin::new(via).to_id(),
        x,
        y,
        width,
        analog_only: false,
        macro_meta: None,
    }
}

/// A caption over a cluster, and where (grid units) it goes.
pub fn cluster_captions(layout: PickerLayout) -> Vec<(&'static str, f32, f32)> {
    if layout.gestures {
        return vec![("TOUCH", 0.0, PAD_ROW_Y - 0.42), ("SWIPE", 3.0, PAD_ROW_Y - 0.42)];
    }
    let mut v = Vec::new();
    if layout.pad {
        let (x, y) = pad_caption_at();
        v.push(("GAMEPAD", x, y));
    }
    if layout.sticks || layout.pad {
        v.push(("STICKS", STICKS_X, STICKS_Y - 0.42));
    }
    if !layout.tz {
        // A Steam Controller has two of these, each with its own gestures.
        v.push((if layout.steam { "TRACKPADS" } else { "TOUCHPAD" }, TOUCHPAD_X, TOUCHPAD_Y - 0.42));
    }
    if layout.orient {
        v.push(("ORIENTATION", ORIENT_X, ORIENT_Y - 0.42));
    }
    if layout.inputs {
        v.push(("GYRO", GYRO_X, GYRO_Y - 0.42));
        v.push(("ACCEL (motion)", ACCEL_X, GYRO_Y - 0.42));
        v.push(("TILT", GYRO_X, TILT_Y - 0.42));
        v.push(("MOUSE SENSOR", ACCEL_X, TILT_Y - 0.42));
    }
    v
}

/// The IMU cells: per family a block of rows, one per axis — the two-sided pin
/// then its two directions, as [`flexinput_core::imu::IMU_PINS`] lists them.
fn imu_cells() -> Vec<KbmCell> {
    use flexinput_core::imu::{ImuKind, IMU_PINS};
    let mut cells = Vec::new();
    let mut row_in_kind = [0usize; 3];
    for axis in IMU_PINS.chunks(3) {
        let kind = axis[0].kind;
        let row = row_in_kind[kind as usize] as f32;
        row_in_kind[kind as usize] += 1;
        let (x, y) = match kind {
            ImuKind::Gyro => (GYRO_X, GYRO_Y),
            ImuKind::Accel => (ACCEL_X, GYRO_Y),
            ImuKind::Tilt => (GYRO_X, TILT_Y),
        };
        for (i, p) in axis.iter().enumerate() {
            cells.push(c(p.id, x + i as f32, y + row));
        }
    }
    cells
}

/// Grid Y where the macro cluster starts (a gap row below the pad's row).
pub const MACRO_Y: f32 = PAD_ROW_Y + 7.6;
/// Macro cells per row before wrapping.
const MACRO_PER_ROW: usize = 14;
/// Grid Y where the layers start: a band of their own, far below any macros
/// (a tab shows only its own cells, so the gap is never seen).
pub const LAYER_Y: f32 = MACRO_Y + 100.0;
/// A layer's cells (Hold, Toggle, On, Off) are this wide, to fit its name.
const LAYER_CELL_W: f32 = 2.0;

/// The cell set actually shown (and navigated) for the current picker mode.
///
/// In Touch-Zones mode a touchpad can't remap to itself, so the touchpad cluster
/// is hidden and analog OUTPUT cells (mouse delta + sticks) go right of the
/// mouse cluster. Those extras must be REAL cells in this list — otherwise gamepad nav
/// (which walks this list) can't reach them, and the focus ring lands on a
/// hidden cell, making the cursor vanish. Single source of truth shared by the
/// renderer, the spatial nav, and activation.
///
/// `macros` is the patch's defined macro ports, laid out as an extra cluster
/// at the bottom, at [`MACRO_Y`].
pub fn picker_cells(
    layout: PickerLayout,
    macros: &[crate::macro_icons::MacroDisplayEntry],
) -> Vec<PickerCell> {
    let PickerLayout { tz, pad, sticks, whole_sticks, inputs, orient, flick, steam, gestures } = layout;
    // A zone's trigger is one of its gestures, so that's all its board has.
    if gestures {
        return TZ_GESTURES.iter().map(PickerCell::from).collect();
    }
    let mut cells: Vec<PickerCell> = KBM_LAYOUT.iter().map(PickerCell::from).collect();
    // The rate OUT column sits on every board: a trackpad swipe, a stick
    // direction or a trigger aims a cursor and turns a wheel from an ordinary
    // mapping card, not only from a Touch Zones one.
    cells.extend(RATE_OUT_CELLS.iter().map(PickerCell::from));
    if flick {
        use flexinput_core::flick::FlickVia;
        let (x, y, w) = FLICK_MOUSE_AT;
        cells.push(flick_cell(FlickVia::Mouse, x, y, w));
        let (x, y) = FLICK_STICK_AT;
        cells.push(flick_cell(FlickVia::Stick, x, y, 1.0));
    }
    if !tz && steam {
        cells.extend(STEAM_TOUCHPADS.iter().map(PickerCell::from));
    } else if !tz {
        cells.extend(TOUCHPAD_LAYOUT.iter().map(PickerCell::from));
    } else {
        // The touchpad cluster is hidden in Touch-Zones mode (a touchpad can't
        // remap to itself); the rate OUT column is already there from
        // [`RATE_OUT_CELLS`], and a zone adds the whole two-dimensional
        // deflection as one XY move, which a card's single input has no second
        // axis to fill. Marked analog-only so they grey out for targets where
        // analog output makes no sense (a Virtual Menu zone triggers a DISCRETE
        // selection); a touch/touchpad zone keeps them enabled
        // (`picker_analog_input_ok` returns true for non-menu touch zones).
        cells.push((&ca("mouse", ANALOG_OUT_X + 2.0, 1.0)).into());
    }
    if pad {
        cells.extend(PAD_LAYOUT.iter().chain(STICK_CLICKS)
            // A Steam Controller read off its own reports has no Misc slots at
            // all: its pad click sits with its pads, and its sensors are named
            // below for what they are.
            .filter(|c| !(steam && !tz && flexinput_core::automap::MISC_PINS.contains(&c.pin)))
            .map(PickerCell::from));
        if steam && !tz {
            cells.extend(STEAM_PAD_LAYOUT.iter().map(PickerCell::from));
        }
    }
    if orient {
        cells.push((&c(flexinput_core::imu::ORIENT_NEUTRAL_PIN, ORIENT_X, ORIENT_Y)).into());
        cells.push((&c(flexinput_core::imu::GYRO_CAL_PIN, ORIENT_X + 1.0, ORIENT_Y)).into());
        // The suppress pair beside them, on the same row: the row's free
        // columns take them, so all four outputs sit side by side.
        cells.push((&c(flexinput_core::imu::GYRO_SUPPRESS_PIN, ORIENT_X + 2.0, ORIENT_Y)).into());
        cells.push((&c(flexinput_core::imu::GYRO_SUPPRESS_TOGGLE_PIN, ORIENT_X + 3.0, ORIENT_Y)).into());
    }
    if sticks {
        cells.extend(STICK_LAYOUT.iter().map(PickerCell::from));
    }
    if whole_sticks {
        cells.extend(WHOLE_STICKS.iter().map(PickerCell::from));
    }
    if inputs {
        cells.extend(imu_cells().iter().map(PickerCell::from));
        cells.push((&c(OPTICAL_CONTACT, ACCEL_X, TILT_Y)).into());
        // The click zones go on the touchpad cluster's last row, which Touch
        // Zones' variant hides — it has no input stage to need them. A Steam
        // Controller's pads are clicked each as a whole.
        if !tz && !steam {
            for (i, pin) in CLICK_ZONES.into_iter().enumerate() {
                cells.push((&c(pin, TOUCHPAD_X + i as f32, TOUCHPAD_Y + 2.0)).into());
            }
        }
    }
    let (layers, macros): (Vec<_>, Vec<_>) = macros.iter()
        .partition(|e| flexinput_core::layers::parse_layer_pin(&e.pin).is_some());
    for (i, entry) in macros.iter().enumerate() {
        cells.push(PickerCell {
            pin: entry.pin.clone(),
            x: (i % MACRO_PER_ROW) as f32,
            y: MACRO_Y + (i / MACRO_PER_ROW) as f32 * 1.1,
            width: 1.0,
            analog_only: false,
            macro_meta: Some((*entry).clone()),
        });
    }
    // A row per layer: its Hold, Toggle, On and Off, in that order.
    let per_row = flexinput_core::layers::LayerAction::ALL.len();
    for (i, entry) in layers.iter().enumerate() {
        cells.push(PickerCell {
            pin: entry.pin.clone(),
            x: (i % per_row) as f32 * (LAYER_CELL_W + 0.1),
            y: LAYER_Y + (i / per_row) as f32 * 1.1,
            width: LAYER_CELL_W,
            analog_only: false,
            macro_meta: Some((*entry).clone()),
        });
    }
    cells
}

/// The picker's tabs. The whole board at a readable scale is bigger than a
/// screen wants, so it's split by what the cells are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickerTab {
    /// The keyboard and mouse (and Touch Zones' analog outputs beside them).
    #[default]
    Kbm,
    /// Everything a pad has: buttons, sticks, touchpad, motion.
    Gamepad,
    /// The patch's Macro Output ports, JSM `@` macros and menu targets.
    Macros,
    /// The patch's layers and its sub-patches', each to hold, toggle, turn on or
    /// turn off.
    Layers,
    /// A MIDI message, built from its type, channel and number rather than picked
    /// from cells (it has none).
    Midi,
}

impl PickerTab {
    pub fn label(self) -> &'static str {
        match self {
            PickerTab::Kbm => "Keyboard & Mouse",
            PickerTab::Gamepad => "Gamepad",
            PickerTab::Macros => "Macros",
            PickerTab::Layers => "Layers",
            PickerTab::Midi => "MIDI",
        }
    }
}

/// Which tab a cell of the full board belongs to — by the band it sits in.
fn cell_tab(cell: &PickerCell) -> PickerTab {
    if cell.macro_meta.is_some() && flexinput_core::layers::parse_layer_pin(&cell.pin).is_some() {
        PickerTab::Layers
    } else if cell.macro_meta.is_some() {
        PickerTab::Macros
    } else if cell.y >= PAD_ROW_Y {
        PickerTab::Gamepad
    } else {
        PickerTab::Kbm
    }
}

/// How far a tab's band moves up to start the tab: to its top row, keeping
/// room above the gamepad's blocks for their captions.
fn tab_shift(tab: PickerTab) -> f32 {
    match tab {
        PickerTab::Kbm => 0.0,
        PickerTab::Gamepad => PAD_ROW_Y - 0.5,
        PickerTab::Macros => MACRO_Y,
        PickerTab::Layers => LAYER_Y,
        PickerTab::Midi => 0.0,
    }
}

/// The full board's cells ([`picker_cells`]) that sit on `tab`, moved up so the
/// tab starts at its top.
pub fn tab_cells(cells: Vec<PickerCell>, tab: PickerTab) -> Vec<PickerCell> {
    let dy = tab_shift(tab);
    cells.into_iter()
        .filter(|c| cell_tab(c) == tab)
        .map(|mut c| { c.y -= dy; c })
        .collect()
}

/// The cluster captions on `tab`, placed as [`tab_cells`] places its cells.
/// Only the gamepad's blocks have captions; a tab names the rest.
pub fn tab_captions(layout: PickerLayout, tab: PickerTab) -> Vec<(&'static str, f32, f32)> {
    if tab != PickerTab::Gamepad {
        return Vec::new();
    }
    let dy = tab_shift(tab);
    cluster_captions(layout).into_iter().map(|(t, x, y)| (t, x, y - dy)).collect()
}

/// Width/height of a cell list in grid units (for sizing the window).
pub fn layout_extent(cells: &[PickerCell]) -> (f32, f32) {
    let mut max_x = 0.0f32;
    let mut max_y = 0.0f32;
    for cell in cells {
        max_x = max_x.max(cell.x + cell.width);
        max_y = max_y.max(cell.y + 1.0);
    }
    (max_x, max_y)
}

/// A valid index into `cells`, clamped.
pub fn clamp_index(cells: &[PickerCell], idx: usize) -> usize {
    idx.min(cells.len().saturating_sub(1))
}

/// A cell's rect in grid units: one row tall.
fn cell_rect(cell: &PickerCell) -> eframe::egui::Rect {
    use eframe::egui;
    egui::Rect::from_min_size(egui::pos2(cell.x, cell.y), egui::vec2(cell.width, 1.0))
}

/// The cell a pad `step` from `from` lands on, by the rules every gamepad walk
/// over a layout follows (`gamepad_nav::nearest_rect_toward`): the same row or
/// column first, then within 60° of the step — and diagonals, so X to Y in the
/// pad's diamond is one step up-right. Returns `from` when no cell lies that way.
pub fn nearest_cell_toward(
    cells: &[PickerCell],
    from: usize,
    step: crate::gamepad_nav::NavStep,
    usable: impl Fn(&PickerCell) -> bool,
) -> usize {
    walk_cells(cells, from, step, usable, &mut None, 0)
}

/// [`nearest_cell_toward`] as a walk, keeping to `lane` (`gamepad_nav::NavLane`,
/// scoped by `scope`, the tab) and moving it on: up from the space bar goes
/// back to the key it was come down from, not to the one over its middle.
pub fn walk_cells(
    cells: &[PickerCell],
    from: usize,
    step: crate::gamepad_nav::NavStep,
    usable: impl Fn(&PickerCell) -> bool,
    lane: &mut Option<crate::gamepad_nav::NavLane>,
    scope: u64,
) -> usize {
    let from = clamp_index(cells, from);
    let Some(here) = cells.get(from) else { return from; };
    crate::gamepad_nav::step_in_lane(
        lane,
        scope,
        (from, cell_rect(here)),
        // Never the current cell or a DISABLED one (an analog output on a
        // discrete target, or a self-target), so focus can't land on — and
        // therefore can't map — a greyed cell.
        cells.iter().enumerate()
            .filter(|&(i, c)| i != from && usable(c))
            .map(|(i, c)| (i, cell_rect(c))),
        step,
    )
    .unwrap_or(from)
}

// ── typing, rather than binding ───────────────────────────────────────────────
//
// The same grid serves a second purpose: entering TEXT from a pad. A JSM comment
// or a quoted config-file name can't be built out of pin ids, and neither can the
// name of a preset. Only what an activated cell MEANS changes, so the layout,
// the spatial navigation and the window stay one implementation.

/// What activating a cell does while the picker is typing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Typed {
    /// Append this character.
    Char(char),
    /// Take the last character back.
    Backspace,
    /// Latch (or unlatch) the shifted form of what follows.
    Caps,
    /// Finish, keeping what was typed. Enter, where a typist expects it.
    Commit,
    /// Finish, keeping nothing. Escape, likewise.
    Cancel,
}

/// The two characters a US keyboard puts on one key.
///
/// Without the shifted halves a comment can't hold a `?` and a file name can't
/// hold a `_`, which are exactly the characters a config wants.
const PAIRS: &[(&str, char, char)] = &[
    ("key_backtick", '`', '~'),
    ("key_num1", '1', '!'), ("key_num2", '2', '@'), ("key_num3", '3', '#'),
    ("key_num4", '4', '$'), ("key_num5", '5', '%'), ("key_num6", '6', '^'),
    ("key_num7", '7', '&'), ("key_num8", '8', '*'), ("key_num9", '9', '('),
    ("key_num0", '0', ')'),
    ("key_minus", '-', '_'), ("key_equals", '=', '+'),
    ("key_openbracket", '[', '{'), ("key_closebracket", ']', '}'),
    ("key_backslash", '\\', '|'),
    ("key_semicolon", ';', ':'), ("key_quote", '\'', '"'),
    ("key_comma", ',', '<'), ("key_period", '.', '>'), ("key_slash", '/', '?'),
];

/// What this cell contributes to what is being typed, or `None` if it
/// contributes nothing — which is what greys it while typing. A function key or
/// a mouse button has no character to give.
pub fn cell_typed(pin: &str, caps: bool) -> Option<Typed> {
    if let Some(rest) = pin.strip_prefix("key_") {
        let mut chars = rest.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if c.is_ascii_alphabetic() {
                return Some(Typed::Char(if caps {
                    c.to_ascii_uppercase()
                } else {
                    c.to_ascii_lowercase()
                }));
            }
        }
    }
    if let Some((_, plain, shifted)) = PAIRS.iter().find(|(p, _, _)| *p == pin) {
        return Some(Typed::Char(if caps { *shifted } else { *plain }));
    }
    Some(match pin {
        "key_space" => Typed::Char(' '),
        "key_backspace" => Typed::Backspace,
        // Any of the keys a typist reaches for to change case — either Shift,
        // sided or not, and Caps Lock.
        "key_shift" | "key_lshift" | "key_rshift" | "key_capslock" => Typed::Caps,
        "key_enter" => Typed::Commit,
        "key_escape" => Typed::Cancel,
        _ => return None,
    })
}

/// The pin a JSM binding would name, for a cell this grid spells differently.
///
/// The layout is built from egui's captured key names, which call the digit row
/// `Num7`; a binding publishes `key_7`, and that is the spelling the name index
/// is keyed by. One rename, in the one place that knows the layout's spelling.
pub fn pin_as_bound(pin: &str) -> &str {
    match pin.strip_prefix("key_num") {
        Some(d) if d.len() == 1 && d.starts_with(|c: char| c.is_ascii_digit()) => {
            match d {
                "0" => "key_0", "1" => "key_1", "2" => "key_2", "3" => "key_3",
                "4" => "key_4", "5" => "key_5", "6" => "key_6", "7" => "key_7",
                "8" => "key_8", _ => "key_9",
            }
        }
        _ => pin,
    }
}

#[cfg(test)]
mod typing_tests {
    use super::*;

    #[test]
    fn the_keys_that_carry_characters_carry_both_of_theirs() {
        assert_eq!(cell_typed("key_a", false), Some(Typed::Char('a')));
        assert_eq!(cell_typed("key_a", true), Some(Typed::Char('A')));
        assert_eq!(cell_typed("key_space", false), Some(Typed::Char(' ')));
        // Shifted halves, without which a comment can't hold a `?` and a file
        // name can't hold a `_`.
        assert_eq!(cell_typed("key_slash", true), Some(Typed::Char('?')));
        assert_eq!(cell_typed("key_minus", true), Some(Typed::Char('_')));
        assert_eq!(cell_typed("key_num1", false), Some(Typed::Char('1')));
        assert_eq!(cell_typed("key_num1", true), Some(Typed::Char('!')));
        // The keys a typist expects to mean something other than a character.
        assert_eq!(cell_typed("key_backspace", false), Some(Typed::Backspace));
        assert_eq!(cell_typed("key_shift", false), Some(Typed::Caps));
        assert_eq!(cell_typed("key_lshift", false), Some(Typed::Caps), "sided too");
        assert_eq!(cell_typed("key_rshift", false), Some(Typed::Caps));
        assert_eq!(cell_typed("key_capslock", false), Some(Typed::Caps));
        // Ctrl, Alt and Win type nothing, sided or not.
        assert_eq!(cell_typed("key_lctrl", false), None);
        assert_eq!(cell_typed("key_rwin", false), None);
        assert_eq!(cell_typed("key_enter", false), Some(Typed::Commit));
        assert_eq!(cell_typed("key_escape", false), Some(Typed::Cancel));
        // And the ones with nothing to give, which is what greys them.
        assert_eq!(cell_typed("key_f5", false), None);
        assert_eq!(cell_typed("mouse_left", false), None);
        assert_eq!(cell_typed("key_arrowup", false), None);
        assert_eq!(cell_typed("touch_swipe_x", false), None);
    }

    /// Every cell on the board either types something or is greyed while
    /// typing — there is no cell that silently does nothing when pressed.
    #[test]
    fn every_key_on_the_board_either_types_or_is_greyed() {
        for cell in KBM_LAYOUT {
            let typed = cell_typed(cell.pin, false);
            let letterish = cell.pin.starts_with("key_")
                && !matches!(
                    cell.pin,
                    "key_f1" | "key_f2" | "key_f3" | "key_f4" | "key_f5" | "key_f6"
                        | "key_f7" | "key_f8" | "key_f9" | "key_f10" | "key_f11" | "key_f12"
                        | "key_tab"
                        | "key_lctrl" | "key_rctrl" | "key_lalt" | "key_ralt"
                        | "key_lwin" | "key_rwin"
                        | "key_printscreen" | "key_pause" | "key_insert" | "key_delete"
                        | "key_home" | "key_end" | "key_pageup" | "key_pagedown"
                        | "key_arrowup" | "key_arrowdown" | "key_arrowleft" | "key_arrowright"
                );
            assert_eq!(
                typed.is_some(),
                letterish,
                "{} types {typed:?}, which is not what its place on a keyboard says",
                cell.pin
            );
        }
    }

    /// The digit row is spelled two ways in this codebase, and only one of them
    /// is what a binding publishes.
    #[test]
    fn the_digit_row_is_asked_for_under_the_name_a_binding_uses() {
        assert_eq!(pin_as_bound("key_num7"), "key_7");
        assert_eq!(pin_as_bound("key_num0"), "key_0");
        assert_eq!(pin_as_bound("key_a"), "key_a", "everything else is left alone");
        assert_eq!(pin_as_bound("mouse_left"), "mouse_left");
        // Every digit cell on the board resolves, so none of them greys out for
        // want of a name.
        for cell in KBM_LAYOUT {
            if cell.pin.starts_with("key_num") {
                let bound = pin_as_bound(cell.pin);
                assert!(
                    bound.len() == 5 && bound.ends_with(|c: char| c.is_ascii_digit()),
                    "{} became {bound}",
                    cell.pin
                );
            }
        }
    }
}

#[cfg(test)]
mod pad_cluster_tests {
    use super::*;

    /// The gamepad cluster can't overlap anything else on the board, and every
    /// cell it adds is one JSM can name — a key you can focus and press that
    /// then does nothing is worse than one that isn't there.
    #[test]
    fn the_gamepad_cluster_sits_clear_of_the_rest_of_the_board() {
        let pad_only = PickerLayout { pad: true, ..Default::default() };
        let with_pad = picker_cells(pad_only, &[]);
        let without = picker_cells(PickerLayout::default(), &[]);
        assert_eq!(with_pad.len(), without.len() + PAD_LAYOUT.len() + STICK_CLICKS.len());

        let overlaps = |a: &PickerCell, b: &PickerCell| {
            a.x < b.x + b.width && b.x < a.x + a.width && (a.y - b.y).abs() < 1.0
        };
        // Every cluster at once, under every touchpad variant.
        for (tz, steam) in [(false, false), (true, false), (false, true)] {
            let all = picker_cells(PickerLayout { tz, pad: true, sticks: true, whole_sticks: true, inputs: true, orient: true, flick: true, steam, gestures: false }, &[]);
            for (i, a) in all.iter().enumerate() {
                for b in all.iter().skip(i + 1) {
                    assert!(!overlaps(a, b), "{} overlaps {} at ({}, {})", a.pin, b.pin, a.x, a.y);
                }
            }
        }
        // And the whole pad row sits above where the macro cluster grows.
        let all = picker_cells(PickerLayout { pad: true, sticks: true, inputs: true, orient: true, ..Default::default() }, &[]);
        for cell in all.iter().filter(|c| c.y >= PAD_ROW_Y) {
            assert!(cell.y + 1.0 <= MACRO_Y, "{} is where macros go", cell.pin);
        }
    }

    /// The flick cells are there only when the layout says so (a target exists),
    /// the mouse's on the keyboard tab and the stick's on the gamepad tab, and
    /// neither can be an input.
    #[test]
    fn the_flick_cells_follow_the_target_and_land_on_their_tabs() {
        use flexinput_core::flick::{FlickPin, FlickVia};
        let mouse = FlickPin::new(FlickVia::Mouse).to_id();
        let stick = FlickPin::new(FlickVia::Stick).to_id();
        let has = |cells: &[PickerCell], pin: &str| cells.iter().any(|c| c.pin == pin);

        let without = picker_cells(PickerLayout { pad: true, orient: true, ..Default::default() }, &[]);
        assert!(!has(&without, &mouse) && !has(&without, &stick), "no target, no flicks");

        let layout = PickerLayout { pad: true, orient: true, flick: true, ..Default::default() };
        let kbm = tab_cells(picker_cells(layout, &[]), PickerTab::Kbm);
        let pad = tab_cells(picker_cells(layout, &[]), PickerTab::Gamepad);
        assert!(has(&kbm, &mouse) && !has(&kbm, &stick));
        assert!(has(&pad, &stick) && !has(&pad, &mouse));

        for pin in [&mouse, &stick] {
            assert!(stage_allows(PickStage::Output, pin));
            assert!(!stage_allows(PickStage::Input, pin), "nothing to read a flick from");
        }
    }

    /// Every cell on the gamepad cluster can START a line — that is what the
    /// cluster is for. Only some of them can END one: a virtual Xbox pad has no
    /// paddles and no Misc buttons, so nothing can be bound TO those, and the
    /// board greys them where a value goes rather than offering a name that
    /// doesn't exist.
    #[test]
    fn every_gamepad_cell_can_start_a_line_and_only_some_can_end_one() {
        let outputs = flexinput_engine::eval::jsm_names_by_pin();
        let inputs = flexinput_engine::eval::jsm_input_names_by_pin();
        for cell in PAD_LAYOUT.iter().chain(STICK_CLICKS) {
            let pin = pin_as_bound(cell.pin);
            assert!(
                inputs.contains_key(pin),
                "{} is on the board but a line can't be started WITH it",
                cell.pin
            );
            if let Some(out) = outputs.get(pin) {
                assert_ne!(
                    inputs.get(pin),
                    Some(out),
                    "{}: the two sides of a line would read the same, which they don't",
                    cell.pin
                );
            }
            assert!(is_pad_cell(cell.pin));
        }
        // What a virtual pad reports, and so what a binding can drive.
        for pin in [
            "btn_south", "btn_east", "btn_west", "btn_north", "btn_lb", "btn_rb",
            "btn_ls", "btn_rs", "btn_back", "btn_start", "btn_guide",
            "dpad_up", "dpad_down", "dpad_left", "dpad_right",
            "left_trigger", "right_trigger",
        ] {
            assert!(outputs.contains_key(pin), "{pin} should be bindable TO");
        }
        // And what it hasn't got. These are inputs only, which is why the board
        // has to know which side of the line it is inserting into.
        for pin in ["btn_paddle_l1", "btn_paddle_r2", "btn_misc1", "btn_misc6", "btn_capture"] {
            assert!(
                !outputs.contains_key(pin),
                "{pin} has an output name now, so it should be offered on both sides"
            );
        }
        assert!(!is_pad_cell("key_a"), "and the keyboard is not the gamepad");
    }

    /// Every character this board can type either has a glyph in the icon set or
    /// is one of the few drawn over the blank key. A tenth one appearing without
    /// a face would just look like a bug.
    #[test]
    fn every_character_the_board_types_has_a_face() {
        /// The glyphs the KB/M set hasn't got. Drawn as text over the blank key.
        const DRAWN_OVER_BLANK: &[char] =
            &['@', '#', '$', '%', '&', '(', ')', '{', '}', '|'];
        for cell in KBM_LAYOUT {
            for caps in [false, true] {
                let Some(Typed::Char(c)) = cell_typed(cell.pin, caps) else { continue };
                if c == ' ' {
                    continue;
                }
                let has_icon = crate::canvas::remapper_icons::char_svg(c).is_some();
                // A letter keeps its pin's icon, which reads the same either way.
                let is_letter = c.is_ascii_alphabetic();
                assert!(
                    has_icon || is_letter || DRAWN_OVER_BLANK.contains(&c),
                    "{:?} on {} (caps={caps}) has no face and isn't listed as drawn",
                    c,
                    cell.pin
                );
            }
        }
        // And the listed ones really are missing, so the list can't rot into a
        // set of characters that quietly have icons now.
        for c in DRAWN_OVER_BLANK {
            assert!(
                crate::canvas::remapper_icons::char_svg(*c).is_none(),
                "{c:?} has an icon now and should be taken off the drawn list"
            );
        }
    }
}

#[cfg(test)]
mod stage_tests {
    use super::*;

    /// Choosing an input greys what can only be sent; choosing an output greys
    /// what can only be read; the pad and its sticks are both.
    #[test]
    fn each_side_of_a_mapping_offers_what_can_sit_there() {
        for pin in ["key_a", "mouse_left", "scroll_up", "touch_swipe_x", "mouse_x", "media_volume_up"] {
            assert!(!stage_allows(PickStage::Input, pin), "{pin} is only ever sent");
            assert!(stage_allows(PickStage::Output, pin), "{pin}");
        }
        for pin in ["imu_gyro_yaw_right", "imu_tilt_roll", "touchpad_left", "touchpad_any", OPTICAL_CONTACT, "touch2_pressure"] {
            assert!(stage_allows(PickStage::Input, pin), "{pin}");
            assert!(!stage_allows(PickStage::Output, pin), "{pin} is only ever read");
        }
    }

    /// A Steam Controller's board has its two pads, touched and clicked, and the
    /// swipe of each, in the trackpad cluster; its stick caps and grips by their
    /// own names, where another pad shows Misc slots; its three-dot button as
    /// Capture; the analog swipe out it can still drive a mouse with; and none of
    /// a one-pad touchpad's zones. Its press is no pick of its own, as a click in
    /// the Analog press mode reads it.
    #[test]
    fn a_steam_controllers_board_has_its_two_pads() {
        let layout = PickerLayout { pad: true, sticks: true, inputs: true, ..Default::default() };
        let pins = |l: PickerLayout| picker_cells(l, &[]).into_iter().map(|c| (c.pin, c.y)).collect::<Vec<_>>();
        let steam = pins(PickerLayout { steam: true, ..layout });
        for p in ["touch1_active", "btn_touchpad", "touch2_active", "btn_touchpad2"] {
            assert!(steam.iter().any(|(c, y)| c == p && *y == TOUCHPAD_Y), "{p} in the trackpad cluster");
        }
        // Each pad's own swipe, in a row of its own under the pads.
        for p in flexinput_core::touchzones::SWIPE_PINS[0] {
            assert!(steam.iter().any(|(c, y)| c == p && *y == TOUCHPAD_Y + 1.0), "{p} on the left pad's row");
        }
        for p in flexinput_core::touchzones::SWIPE_PINS[1] {
            assert!(steam.iter().any(|(c, y)| c == p && *y == TOUCHPAD_Y + 2.0), "{p} on the right pad's row");
        }
        // The pad's area made bipolar, each pad's pair beside its arrows.
        for p in flexinput_core::touchzones::SWIPE_AXIS_PINS[0] {
            assert!(steam.iter().any(|(c, y)| c == p && *y == TOUCHPAD_Y + 1.0),
                "{p} beside the left pad's directions");
        }
        for p in flexinput_core::touchzones::SWIPE_AXIS_PINS[1] {
            assert!(steam.iter().any(|(c, y)| c == p && *y == TOUCHPAD_Y + 2.0),
                "{p} beside the right pad's");
        }
        // The analog swipe OUT, which a trackpad driving a mouse needs, stays.
        for p in ["touch_swipe_x", "touch_swipe_y"] {
            assert!(steam.iter().any(|(c, y)| c == p && *y == TOUCHPAD_Y + 3.0),
                "{p} still turns a pad into movement");
        }
        // Its sensors, named for what they are, in the cells another pad's Misc
        // slots take — and no Misc slots at all.
        for p in ["btn_cap_l", "btn_cap_r", "btn_grip_l", "btn_grip_r"] {
            assert!(steam.iter().any(|(c, y)| c == p && *y == PAD_Y + 6.0), "{p} where the Misc slots sit");
        }
        assert!(steam.iter().any(|(c, y)| c == "btn_capture" && *y == PAD_Y + 6.0),
            "its three-dot button is the Capture a Switch Pro has");
        for p in flexinput_core::automap::MISC_PINS {
            assert!(!steam.iter().any(|(c, _)| c == p), "{p} is not on a pad that names its own controls");
        }
        for p in ["touch_left", "touchpad_center", "touchpad_any", "btn_mute", "touch1_pressure"] {
            assert!(!steam.iter().any(|(c, _)| c == p), "{p}");
        }
        let other = pins(layout);
        assert!(other.iter().any(|(c, y)| c == "btn_misc2" && *y == PAD_Y + 6.0), "another pad's Misc 2 stays");
        assert!(other.iter().any(|(c, _)| c == "btn_misc1"), "and its Misc 1");
        for p in ["btn_touchpad2", "btn_cap_l", "btn_grip_r"] {
            assert!(!other.iter().any(|(c, _)| c == p), "{p} is this pad's, not every pad's");
        }
        for p in flexinput_core::touchzones::SWIPE_PINS.iter().flatten()
            .chain(flexinput_core::touchzones::SWIPE_AXIS_PINS.iter().flatten())
        {
            assert!(!other.iter().any(|(c, _)| c == p), "{p} fits a pad with touch fields, not every pad");
        }
        assert!(other.iter().any(|(c, _)| c == "touchpad_center"));
        assert!(!other.iter().any(|(c, _)| c == "touch1_pressure"));
        for pin in ["btn_south", "left_trigger", "dpad_up", "left_stick_up", "left_stick", "touch_left", "btn_touchpad"] {
            assert!(stage_allows(PickStage::Input, pin), "{pin}");
            assert!(stage_allows(PickStage::Output, pin), "{pin}");
        }
        // A swipe is read, never driven: the touchpad's analog swipe OUT is the
        // other way round, and both are on the board. A swipe axis is read in the
        // Analog mode, so it takes both its card's readings like a stick does.
        for pin in ["touch1_swipe_up", "touch2_swipe_left", "touch1_swipe_right",
            "touch1_swipe_x", "touch2_swipe_y"] {
            assert!(stage_allows(PickStage::Input, pin), "{pin}");
            assert!(!stage_allows(PickStage::Output, pin), "{pin} is a gesture, not a target");
        }
        for pin in ["touch1_swipe_x", "touch1_swipe_y", "touch2_swipe_x", "touch2_swipe_y"] {
            assert!(flexinput_engine::pin_allows_analog_mode(pin), "{pin} reads how far");
        }
        assert!(!stage_allows(PickStage::Input, "touch_swipe_x"), "the swipe OUT is not an input");
        assert!(!stage_allows(PickStage::Input, "macro:1f3a9c2b"), "a macro port is a target");
    }

    /// The analog rate OUT column — a pointer velocity, a wheel rate — sits on
    /// EVERY board, not only Touch Zones': a swipe, a stick direction or a
    /// trigger aims a cursor and turns a wheel from an ordinary mapping card.
    /// They are sent, never read, and grey out (analog-only) on a card with no
    /// analog input. Only a zone also sends the pair as one XY move.
    #[test]
    fn an_analog_input_can_be_sent_at_a_pointer_or_a_wheel() {
        let base = PickerLayout { pad: true, sticks: true, inputs: true, ..Default::default() };
        let cell = |l: PickerLayout, p: &str| {
            picker_cells(l, &[]).into_iter().find(|c| c.pin == p)
        };
        for p in ["mouse_x", "mouse_y", "scroll_x", "scroll_y",
            "trackpad_scroll_x", "trackpad_scroll_y"] {
            assert!(cell(base, p).is_some_and(|c| c.analog_only), "{p} on an ordinary board");
            assert!(cell(PickerLayout { tz: true, ..base }, p).is_some(), "{p} on Touch Zones' board");
            assert!(cell(PickerLayout { steam: true, ..base }, p).is_some(),
                "{p} on a Steam Controller's board");
            assert!(!stage_allows(PickStage::Input, p), "{p} is a rate sent, not a state read");
            assert!(stage_allows(PickStage::Output, p), "{p}");
        }
        assert!(cell(PickerLayout { tz: true, ..base }, "mouse").is_some(),
            "a zone's two-dimensional deflection fills the XY move");
        assert!(cell(base, "mouse").is_none(),
            "an ordinary card's single input takes the two axes instead");
    }

    /// A Touch Zones zone's trigger is chosen from its gestures alone — a touch, a
    /// click, a swipe four ways, with no pad or finger to them — all on the one tab;
    /// they are read, never sent, and no other board carries them.
    #[test]
    fn a_zones_gesture_board_has_its_gestures_alone() {
        let board = PickerLayout { tz: true, pad: true, sticks: true, whole_sticks: true, orient: true, gestures: true, ..Default::default() };
        let pins: Vec<String> = picker_cells(board, &[]).into_iter().map(|c| c.pin).collect();
        assert_eq!(pins, ["tz_touch", "tz_click", "tz_swipe_up", "tz_swipe_down", "tz_swipe_left", "tz_swipe_right"]);
        let on_tab = tab_cells(picker_cells(board, &[]), PickerTab::Gamepad);
        assert_eq!(on_tab.len(), pins.len(), "one tab holds them all");
        assert!(on_tab.iter().all(|c| c.y >= 0.0), "from its top");
        for p in &pins {
            assert!(stage_allows(PickStage::Input, p) && !stage_allows(PickStage::Output, p), "{p} is read, not sent");
        }
        let output_board = PickerLayout { gestures: false, ..board };
        assert!(picker_cells(output_board, &[]).iter().all(|c| !is_tz_gesture(&c.pin)), "nor on the outputs' board");
        assert_eq!(cell_caption("tz_touch", false), Some("touch"));
        assert_eq!(cell_caption("tz_click", false), Some("click"));
    }

    /// The picker draws a cell in the pad's dialect on its board AND in the
    /// preview bar above it, from one question: a Steam Controller's swipe cells
    /// carry the letter saying which pad was swiped, and their square-pad art,
    /// only in that dialect — so a bar that asked a narrower question than the
    /// board showed the pick without either.
    #[test]
    fn a_pads_cell_is_drawn_in_its_dialect_wherever_it_shows() {
        for p in flexinput_core::touchzones::SWIPE_PINS.iter().flatten()
            .chain(flexinput_core::touchzones::SWIPE_AXIS_PINS.iter().flatten())
        {
            assert!(is_touchpad_cell(p), "{p} is a touchpad cluster cell");
            assert!(is_pad_dialect_cell(p), "{p} wears the pad's dialect");
        }
        for p in ["btn_touchpad", "btn_touchpad2", "touch1_active", "btn_cap_l", "left_stick"] {
            assert!(is_pad_dialect_cell(p), "{p}");
        }
        assert!(!is_pad_dialect_cell("key_a"), "the keyboard keeps its own glyphs");
        assert!(!is_pad_dialect_cell("mouse_x"), "and so does the mouse");
        // A zone's gestures are picked from a board of their own. They name the
        // gesture, not a pad's shape, so they wear the pad's dialect too: the
        // board of a Steam Controller shows its square pads, and a DualSense
        // keeps its wide bar.
        for c in TZ_GESTURES {
            assert!(is_touchpad_cell(c.pin), "{} is a touchpad cluster cell", c.pin);
            assert!(is_pad_dialect_cell(c.pin), "{} wears the pad's dialect", c.pin);
        }
        use crate::canvas::remapper_icons::{pin_svg, Skin};
        assert_eq!(pin_svg(Skin::Steam, "tz_touch"), pin_svg(Skin::Steam, "touch_center"),
            "the square pad, as the pad's own touch cell");
        assert_eq!(pin_svg(Skin::Steam, "tz_swipe_left"), pin_svg(Skin::Steam, "touch1_swipe_left"),
            "and its swipe");
        assert_ne!(pin_svg(Skin::Playstation, "tz_touch"), pin_svg(Skin::Steam, "tz_touch"),
            "a DualSense keeps its bar");
    }

    /// Every IMU cell wears its glyph.
    #[test]
    fn every_imu_input_has_a_glyph() {
        use flexinput_core::imu::IMU_PINS;
        for p in IMU_PINS {
            assert!(crate::canvas::remapper_icons::pin_svg(crate::canvas::remapper_icons::Skin::Kbm, p.id).is_some(), "{}", p.id);
        }
    }

    /// Every media key is on the keyboard tab, as an output only.
    #[test]
    fn the_media_keys_are_on_the_keyboard_tab() {
        let cells = tab_cells(picker_cells(PickerLayout::default(), &[]), PickerTab::Kbm);
        for k in flexinput_core::media::MEDIA_KEYS {
            assert!(cells.iter().any(|c| c.pin == k.pin), "{} missing", k.pin);
            assert!(!stage_allows(PickStage::Input, k.pin) && stage_allows(PickStage::Output, k.pin));
            assert_eq!(cell_typed(k.pin, false), None, "{} types nothing", k.pin);
        }
    }

    /// Every IMU input is on the board, and only when asked for.
    #[test]
    fn the_imu_cluster_holds_every_imu_input() {
        let with = picker_cells(PickerLayout { pad: true, sticks: true, inputs: true, ..Default::default() }, &[]);
        for p in flexinput_core::imu::IMU_PINS {
            assert!(with.iter().any(|c| c.pin == p.id), "{} missing", p.id);
        }
        let without = picker_cells(PickerLayout { pad: true, sticks: true, ..Default::default() }, &[]);
        assert!(without.iter().all(|c| !flexinput_core::imu::is_imu_pin(&c.pin)));
        assert!(without.iter().all(|c| !c.pin.starts_with("touchpad_")));
    }
}

#[cfg(test)]
mod tab_tests {
    use super::*;

    /// Set Neutral Forward, Calibrate Gyro and the two Native Gyro Suppress
    /// are a card's outputs on the Gamepad tab, and only there for a mapping
    /// card — JSM can't name them.
    #[test]
    fn the_orientation_and_suppress_outputs_are_gamepad_tab_outputs() {
        use flexinput_core::imu::{
            GYRO_CAL_PIN, GYRO_SUPPRESS_PIN, GYRO_SUPPRESS_TOGGLE_PIN, ORIENT_NEUTRAL_PIN,
        };
        for pin in [ORIENT_NEUTRAL_PIN, GYRO_CAL_PIN, GYRO_SUPPRESS_PIN, GYRO_SUPPRESS_TOGGLE_PIN] {
            let card = picker_cells(PickerLayout { pad: true, orient: true, ..Default::default() }, &[]);
            assert!(tab_cells(card, PickerTab::Gamepad).iter().any(|c| c.pin == pin), "{pin}");
            let jsm = picker_cells(PickerLayout { pad: true, ..Default::default() }, &[]);
            assert!(jsm.iter().all(|c| c.pin != pin), "{pin}");
            assert!(stage_allows(PickStage::Output, pin) && !stage_allows(PickStage::Input, pin), "{pin}");
            assert!(crate::canvas::remapper_icons::pin_svg(crate::canvas::remapper_icons::Skin::Auto, pin).is_some(), "{pin}");
        }
    }

    /// Every cell of the full board lands on exactly one tab, each tab starts
    /// at its top, and the gamepad's captions stay on the board.
    #[test]
    fn the_tabs_split_the_board_between_them() {
        let macros = vec![crate::macro_icons::MacroDisplayEntry {
            pin: flexinput_core::macros::macro_pin_id("1f3a9c2b"),
            name: "Reload".into(),
            icon: String::new(),
            icon_svg: String::new(),
            signal_type: flexinput_core::SignalType::Bool,
            tint: None,
        }];
        let layout = PickerLayout { pad: true, sticks: true, inputs: true, ..Default::default() };
        let all = picker_cells(layout, &macros);
        let tabs = [PickerTab::Kbm, PickerTab::Gamepad, PickerTab::Macros];
        let split: Vec<Vec<PickerCell>> = tabs.iter().map(|t| tab_cells(all.clone(), *t)).collect();
        assert_eq!(split.iter().map(Vec::len).sum::<usize>(), all.len());
        assert!(split[0].iter().any(|c| c.pin == "key_a"));
        assert!(split[1].iter().any(|c| c.pin == "btn_south"));
        assert!(split[1].iter().any(|c| c.pin == "imu_tilt_left"));
        assert!(split[1].iter().any(|c| c.pin == "touch_left"));
        assert_eq!(split[2].len(), 1);
        for (t, cells) in tabs.iter().zip(&split) {
            let top = cells.iter().map(|c| c.y).fold(f32::INFINITY, f32::min);
            assert!((0.0..=0.5).contains(&top), "{t:?} starts at {top}");
        }
        for (name, _, y) in tab_captions(layout, PickerTab::Gamepad) {
            assert!(y >= 0.0, "{name} is above the board");
        }
    }
}

// ── timed outputs, as the picker edits them ──────────────────────────────────
//
// An output list can carry time: a gap before a pick (it starts that long
// after the pick before it) and a pick's own duration (how long it stays on,
// instead of as long as the card's input does). They're kept beside the pins
// in two arrays — the engine's `out_gap` / `out_dur` on a card, `<draft>_gap`
// / `<draft>_dur` on a draft — so everything that reads a list of pins still
// reads one.

/// The params a draft's timing is kept in, beside the draft `key` itself.
pub fn timing_keys(key: &str) -> (String, String) {
    (format!("{key}_gap"), format!("{key}_dur"))
}

/// Gap a fresh "+ Gap" starts at, ms.
pub const DEFAULT_GAP_MS: f32 = 50.0;
/// Duration a pick's first own-duration step starts at, ms.
pub const DEFAULT_DUR_MS: f32 = 50.0;
/// One Up / Down of a gap or a duration, ms.
pub const TIME_STEP_MS: f32 = 10.0;
/// One Up / Down with fine adjustment on, ms.
pub const FINE_STEP_MS: f32 = 1.0;
/// The shortest a gap can be set to, ms: stepping or typing it smaller
/// doesn't remove it (that's Delete).
pub const MIN_GAP_MS: f32 = 1.0;

/// One thing in a chord list the picker can focus: a pick, or the gap before
/// pick `i` (`i == len` is a gap waiting for the next pick).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChordElem {
    Item(usize),
    Gap(usize),
}

/// An edit to the chord list, from a click in the picker window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChordEdit {
    Delete(ChordElem),
    /// A gap after this element, or at the end.
    InsertGap(Option<ChordElem>),
    SetGap(usize, f32),
    SetDur(usize, Option<f32>),
    /// A bound flick's turn and time, which its pin carries.
    SetFlick(usize, flexinput_core::flick::FlickPin),
}

/// A chord list with its timing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TimedChord {
    pub pins: Vec<String>,
    /// The gap before each pick, ms; one longer than `pins`.
    pub gaps: Vec<f32>,
    /// Each pick's own duration, ms; `None` = the card's input's.
    pub durs: Vec<Option<f32>>,
}

impl TimedChord {
    /// From stored params: missing or short timing arrays read as no timing.
    pub fn from_params(
        pins: Vec<String>,
        gaps: Option<&serde_json::Value>,
        durs: Option<&serde_json::Value>,
    ) -> Self {
        let n = pins.len();
        let arr = |v: Option<&serde_json::Value>| v.and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let gaps_v = arr(gaps);
        let durs_v = arr(durs);
        TimedChord {
            gaps: (0..=n).map(|i| gaps_v.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0).max(0.0) as f32).collect(),
            durs: (0..n).map(|i| durs_v.get(i).and_then(|v| v.as_f64()).map(|v| v.max(0.0) as f32)).collect(),
            pins,
        }
    }

    /// Whether picking `pin` next adds it: a new pin always does; one already
    /// in the list only once a gap has passed since its latest pick, so it's
    /// a second press rather than the same key twice in one chord.
    pub fn takes(&self, pin: &str) -> bool {
        match self.pins.iter().rposition(|p| p == pin) {
            None => true,
            Some(k) => self.gaps.get(k + 1..).is_some_and(|g| g.iter().any(|&g| g > 0.0)),
        }
    }

    /// Add a pick at the end, after the gap waiting for it.
    pub fn push(&mut self, pin: String) {
        self.pins.push(pin);
        self.durs.push(None);
        self.gaps.push(0.0);
    }

    /// A Learn press into this list: a timed list is a sequence being built,
    /// so the press adds to it (each pin `takes` allows); a plain one is
    /// replaced by it, as a fresh chord. Returns the new picks.
    pub fn learn_press(&self, pressed: &[String]) -> Vec<String> {
        if !self.is_timed() {
            return pressed.to_vec();
        }
        let mut c = self.clone();
        for p in pressed {
            if c.takes(p) {
                c.push(p.clone());
            }
        }
        c.pins
    }

    pub fn is_timed(&self) -> bool {
        self.gaps.iter().any(|&g| g > 0.0) || self.durs.iter().any(Option::is_some)
    }

    /// The gaps as stored: trailing zeros dropped, empty when there are none.
    pub fn gaps_json(&self) -> serde_json::Value {
        let last = self.gaps.iter().rposition(|&g| g > 0.0).map_or(0, |i| i + 1);
        serde_json::Value::Array(self.gaps[..last].iter().map(|&g| serde_json::json!(g)).collect())
    }

    /// The durations as stored: trailing defaults dropped.
    pub fn durs_json(&self) -> serde_json::Value {
        let last = self.durs.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
        serde_json::Value::Array(self.durs[..last].iter().map(|d| match d {
            Some(ms) => serde_json::json!(ms),
            None => serde_json::Value::Null,
        }).collect())
    }

    /// The list as shown: each pick, with its gap before it when it has one
    /// (and a waiting gap at the end). `timed = false` (an input) shows picks
    /// only.
    pub fn elems(&self, timed: bool) -> Vec<ChordElem> {
        let mut v = Vec::new();
        for i in 0..=self.pins.len() {
            if timed && self.gaps.get(i).is_some_and(|&g| g > 0.0) {
                v.push(ChordElem::Gap(i));
            }
            if i < self.pins.len() {
                v.push(ChordElem::Item(i));
            }
        }
        v
    }

    /// Take an element out. A pick goes with the gap before it; a gap goes to
    /// nothing, joining what's either side of it.
    pub fn delete(&mut self, e: ChordElem) {
        match e {
            ChordElem::Item(i) if i < self.pins.len() => {
                self.pins.remove(i);
                self.durs.remove(i);
                self.gaps.remove(i);
            }
            ChordElem::Gap(i) if i < self.gaps.len() => self.gaps[i] = 0.0,
            _ => {}
        }
    }

    /// A gap after `e` (after the last pick when `None`), unless one is there.
    /// Returns where it is.
    pub fn insert_gap_after(&mut self, e: Option<ChordElem>) -> ChordElem {
        let i = match e {
            Some(ChordElem::Item(i)) => i + 1,
            Some(ChordElem::Gap(i)) => return ChordElem::Gap(i),
            None => self.pins.len(),
        };
        if self.gaps[i] <= 0.0 {
            self.gaps[i] = DEFAULT_GAP_MS;
        }
        ChordElem::Gap(i)
    }

    /// The bound flick pick `i` is, if it is one.
    pub fn flick_at(&self, i: usize) -> Option<flexinput_core::flick::FlickPin> {
        flexinput_core::flick::FlickPin::parse(self.pins.get(i)?)
    }

    /// One step of a bound flick's own time, by [`TIME_STEP_MS`] — or by
    /// [`FINE_STEP_MS`] when `fine`. Nothing on any other element.
    pub fn nudge_flick_time(&mut self, e: ChordElem, dir: i32, fine: bool) {
        let ChordElem::Item(i) = e else { return };
        let Some(p) = self.flick_at(i) else { return };
        let unit = if fine { FINE_STEP_MS } else { TIME_STEP_MS };
        self.pins[i] = p.step_ms(dir, unit as u32).to_id();
    }

    /// One step up (`dir > 0`) or down, by [`TIME_STEP_MS`] — or by
    /// [`FINE_STEP_MS`] when `fine`: a gap down to [`MIN_GAP_MS`] (Delete
    /// takes it out, not a step); a pick's duration from the input's up to
    /// [`DEFAULT_DUR_MS`] and on, and back down past the smallest step to the
    /// input's again. A bound flick has no duration of that kind: the step is
    /// its turn, by 45° or a degree (see `FlickPin::step_deg`).
    pub fn nudge(&mut self, e: ChordElem, dir: i32, fine: bool) {
        if let ChordElem::Item(i) = e {
            if let Some(p) = self.flick_at(i) {
                self.pins[i] = p.step_deg(dir, fine).to_id();
                return;
            }
        }
        let unit = if fine { FINE_STEP_MS } else { TIME_STEP_MS };
        let step = unit * dir.signum() as f32;
        match e {
            ChordElem::Gap(i) if i < self.gaps.len() => {
                let g = self.gaps[i];
                // Up from the floor lands on the step, not one past it.
                self.gaps[i] = if dir > 0 && g < unit { unit } else { (g + step).max(MIN_GAP_MS) };
            }
            ChordElem::Item(i) if i < self.durs.len() => {
                self.durs[i] = match self.durs[i] {
                    None if dir > 0 => Some(DEFAULT_DUR_MS),
                    None => None,
                    Some(d) if d + step < unit => None,
                    Some(d) => Some(d + step),
                };
            }
            _ => {}
        }
    }

    pub fn apply(&mut self, edit: ChordEdit) {
        match edit {
            ChordEdit::Delete(e) => self.delete(e),
            ChordEdit::InsertGap(after) => {
                self.insert_gap_after(after);
            }
            ChordEdit::SetGap(i, ms) => {
                if let Some(g) = self.gaps.get_mut(i) { *g = ms.max(MIN_GAP_MS); }
            }
            ChordEdit::SetDur(i, ms) => {
                if let Some(d) = self.durs.get_mut(i) { *d = ms.map(|m| m.max(1.0)); }
            }
            ChordEdit::SetFlick(i, p) => {
                if let Some(pin) = self.pins.get_mut(i) { *pin = p.to_id(); }
            }
        }
    }
}

#[cfg(test)]
mod timed_chord_tests {
    use super::*;

    fn chord(pins: &[&str]) -> TimedChord {
        TimedChord::from_params(pins.iter().map(|p| p.to_string()).collect(), None, None)
    }

    // A flick's Up / Down is its turn (45°, or a degree on fine) and its time a
    // step of its own, and neither touches the chord's timing: a card with one
    // stays a plain chord.
    #[test]
    fn a_flick_steps_its_turn_and_its_time_in_its_pin() {
        let mut c = chord(&["key_a", "flick:mouse:90"]);
        c.nudge(ChordElem::Item(1), 1, false);
        assert_eq!(c.pins[1], "flick:mouse:135");
        c.nudge(ChordElem::Item(1), -1, true);
        assert_eq!(c.pins[1], "flick:mouse:134");
        c.nudge_flick_time(ChordElem::Item(1), 1, false);
        assert_eq!(c.pins[1], "flick:mouse:134:100");
        assert!(!c.is_timed(), "its time lives in the pin");
        assert_eq!(c.durs_json(), serde_json::json!([]));
        // On the other pick, Up / Down is still its duration, and the flick's
        // time step does nothing.
        c.nudge(ChordElem::Item(0), 1, false);
        assert_eq!(c.durs[0], Some(DEFAULT_DUR_MS));
        c.nudge_flick_time(ChordElem::Item(0), 1, false);
        assert_eq!(c.pins[0], "key_a");
    }

    // Two different turns can sit in one chord; one turn repeats only after a
    // gap, like any pin — and a new flick picked after retiming the first is new.
    #[test]
    fn a_flick_repeats_by_what_it_turns() {
        let mut c = chord(&["flick:mouse:90"]);
        assert!(!c.takes("flick:mouse:90"));
        c.nudge(ChordElem::Item(0), 1, false);
        assert!(c.takes("flick:mouse:90"), "the first has moved on to 135°");
    }

    #[test]
    fn a_plain_list_has_no_timing_and_stores_none() {
        let c = chord(&["key_a", "key_b"]);
        assert!(!c.is_timed());
        assert_eq!(c.elems(true), [ChordElem::Item(0), ChordElem::Item(1)]);
        assert_eq!(c.gaps_json(), serde_json::json!([]));
        assert_eq!(c.durs_json(), serde_json::json!([]));
    }

    // Pick, + Gap, pick: the gap sits before the second pick, and is what
    // gets stored.
    #[test]
    fn a_gap_inserted_at_the_end_is_the_next_picks() {
        let mut c = chord(&["key_lctrl"]);
        assert_eq!(c.insert_gap_after(None), ChordElem::Gap(1));
        assert_eq!(c.elems(true), [ChordElem::Item(0), ChordElem::Gap(1)], "waiting for the pick");
        c.pins.push("key_c".into());
        let c = TimedChord::from_params(c.pins.clone(), Some(&c.gaps_json()), Some(&c.durs_json()));
        assert_eq!(c.elems(true), [ChordElem::Item(0), ChordElem::Gap(1), ChordElem::Item(1)]);
        assert_eq!(c.gaps_json(), serde_json::json!([0.0, 50.0]));
        assert_eq!(c.elems(false), [ChordElem::Item(0), ChordElem::Item(1)], "an input shows no time");
    }

    // East, + Gap, East: a second press. Without a gap since it, it's the
    // same key twice in one chord, and isn't taken.
    #[test]
    fn a_pin_repeats_only_after_a_gap() {
        let mut c = chord(&["btn_east"]);
        assert!(!c.takes("btn_east"));
        assert!(c.takes("btn_south"));
        c.insert_gap_after(None);
        assert!(c.takes("btn_east"));
        let mut c = chord(&["btn_east", "btn_south"]);
        c.gaps[1] = 50.0;
        assert!(c.takes("btn_east"), "a gap anywhere after it will do");
        assert!(!c.takes("btn_south"));
    }

    // Learn into a timed list adds to it; into a plain one, a fresh press is a
    // new chord.
    #[test]
    fn learn_adds_to_a_timed_list_and_replaces_a_plain_one() {
        let s = |v: &[&str]| v.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        let plain = chord(&["key_a"]);
        assert_eq!(plain.learn_press(&s(&["key_b"])), s(&["key_b"]));
        let mut timed = chord(&["btn_east"]);
        timed.insert_gap_after(None);
        assert_eq!(timed.learn_press(&s(&["btn_east", "key_c"])), s(&["btn_east", "btn_east", "key_c"]));
        let mut dur = chord(&["btn_east"]);
        dur.durs[0] = Some(30.0);
        assert_eq!(dur.learn_press(&s(&["btn_east", "key_c"])), s(&["btn_east", "key_c"]),
            "no gap since East: it's already down");
    }

    #[test]
    fn deleting_a_pick_takes_its_gap_and_a_gap_just_goes() {
        let mut c = chord(&["key_a", "key_b", "key_c"]);
        c.gaps[1] = 50.0;
        c.gaps[2] = 80.0;
        c.durs[1] = Some(30.0);
        c.delete(ChordElem::Item(1));
        assert_eq!(c.pins, ["key_a", "key_c"]);
        assert_eq!(c.gaps, [0.0, 80.0, 0.0]);
        assert_eq!(c.durs, [None, None]);
        c.delete(ChordElem::Gap(1));
        assert!(!c.is_timed());
    }

    // Up from the input's duration starts at 50 ms and steps by 10; Down past
    // the smallest step goes back to the input's. A gap steps down to 1 ms and
    // stays: only Delete takes it out.
    #[test]
    fn nudging_steps_durations_and_gaps() {
        let mut c = chord(&["key_a", "key_b"]);
        c.nudge(ChordElem::Item(0), 1, false);
        assert_eq!(c.durs[0], Some(50.0));
        c.nudge(ChordElem::Item(0), 1, false);
        assert_eq!(c.durs[0], Some(60.0));
        c.nudge(ChordElem::Item(0), 1, true);
        assert_eq!(c.durs[0], Some(61.0), "fine: 1 ms");
        c.durs[0] = Some(10.0);
        c.nudge(ChordElem::Item(0), -1, false);
        assert_eq!(c.durs[0], None);
        c.durs[0] = Some(2.0);
        c.nudge(ChordElem::Item(0), -1, true);
        assert_eq!(c.durs[0], Some(1.0));
        c.nudge(ChordElem::Item(0), -1, true);
        assert_eq!(c.durs[0], None, "fine steps down past 1 ms to the input's");
        c.gaps[1] = 10.0;
        c.nudge(ChordElem::Gap(1), -1, false);
        assert_eq!(c.gaps[1], 1.0);
        c.nudge(ChordElem::Gap(1), -1, false);
        assert_eq!(c.gaps[1], 1.0, "a step never removes it");
        c.nudge(ChordElem::Gap(1), 1, true);
        assert_eq!(c.gaps[1], 2.0, "fine: 1 ms");
        c.nudge(ChordElem::Gap(1), 1, false);
        assert_eq!(c.gaps[1], 10.0, "a coarse step from under 10 ms lands on 10");
        c.nudge(ChordElem::Gap(1), 1, false);
        assert_eq!(c.gaps[1], 20.0);
        c.gaps[1] = 1.0;
        c.nudge(ChordElem::Gap(1), 1, false);
        assert_eq!(c.gaps[1], 10.0);
        c.apply(ChordEdit::SetGap(1, 0.0));
        assert_eq!(c.gaps[1], 1.0, "nor does typing 0");
        c.delete(ChordElem::Gap(1));
        assert!(!c.is_timed());
    }
}

/// Walking the board with the pad: the gamepad cluster's diamond and plus.
#[cfg(test)]
mod board_walk_tests {
    use super::*;
    use crate::gamepad_nav::NavStep;

    fn pad() -> Vec<PickerCell> {
        PAD_LAYOUT.iter().map(PickerCell::from).collect()
    }

    fn from(cells: &[PickerCell], pin: &str, step: NavStep) -> String {
        let at = cells.iter().position(|c| c.pin == pin).unwrap();
        cells[nearest_cell_toward(cells, at, step, |_| true)].pin.clone()
    }

    /// The reported bug: X to Y meant going round by something in line with
    /// Y. A diagonal goes straight there, round the whole diamond.
    #[test]
    fn the_face_buttons_walk_round_their_diamond_diagonally() {
        let c = pad();
        let (ur, ul, dr, dl) = (NavStep { x: 1, y: -1 }, NavStep { x: -1, y: -1 },
            NavStep { x: 1, y: 1 }, NavStep { x: -1, y: 1 });
        assert_eq!(from(&c, "btn_west", ur), "btn_north");
        assert_eq!(from(&c, "btn_north", dr), "btn_east");
        assert_eq!(from(&c, "btn_east", dl), "btn_south");
        assert_eq!(from(&c, "btn_south", ul), "btn_west");
        // The D-pad's plus likewise.
        assert_eq!(from(&c, "dpad_left", ur), "dpad_up");
        assert_eq!(from(&c, "dpad_down", ur), "dpad_right");
    }

    /// Straight steps stay in their row or column, as they did.
    #[test]
    fn straight_steps_keep_to_the_row_or_column() {
        let c = pad();
        assert_eq!(from(&c, "btn_south", NavStep::UP), "btn_north", "through the diamond, not to X beside");
        assert_eq!(from(&c, "btn_west", NavStep::RIGHT), "btn_east");
        assert_eq!(from(&c, "btn_west", NavStep::UP), "btn_start");
        assert_eq!(from(&c, "dpad_up", NavStep::DOWN), "dpad_down");
        assert_eq!(from(&c, "left_trigger", NavStep::DOWN), "btn_lb");
        // Nothing that way: it stays.
        assert_eq!(from(&c, "right_trigger", NavStep::RIGHT), "right_trigger");
    }
}

/// The keyboard walked with the pad keeps to the lane it came down.
#[cfg(test)]
mod lane_walk_tests {
    use super::*;
    use crate::gamepad_nav::NavStep;

    /// The reported bug: up from the space bar always went to B, over its
    /// middle, wherever it had been come down to from.
    #[test]
    fn up_from_the_space_bar_goes_back_to_the_key_it_was_come_down_from() {
        let cells: Vec<PickerCell> = KBM_LAYOUT.iter().map(PickerCell::from).collect();
        let at = |pin: &str| cells.iter().position(|c| c.pin == pin).unwrap();
        for key in ["key_c", "key_v", "key_n", "key_m"] {
            let mut lane = None;
            let space = walk_cells(&cells, at(key), NavStep::DOWN, |_| true, &mut lane, 0);
            assert_eq!(cells[space].pin, "key_space", "down from {key}");
            let back = walk_cells(&cells, space, NavStep::UP, |_| true, &mut lane, 0);
            assert_eq!(cells[back].pin, key, "back up from the space bar");
        }
        // Come to some other way, it's the key over its middle, as before.
        let back = walk_cells(&cells, at("key_space"), NavStep::UP, |_| true, &mut None, 0);
        assert_eq!(cells[back].pin, "key_b");
    }
}

#[cfg(test)]
mod midi_tab_tests {
    use super::{midi_tab_pin, PickStage, PickerTab};
    use flexinput_core::midi::{Channel, MidiPin};

    // The MIDI tab adds a message to either side, by the side's rule: a note on any channel
    // is an input (it listens on all of them) but no output (a message goes on one); on one
    // channel it's both. An unfinished message goes nowhere.
    #[test]
    fn the_midi_tab_adds_by_the_sides_rule() {
        let any = MidiPin::Note { ch: Channel::Any, note: 60 };
        let one = MidiPin::Note { ch: Channel::Ch(0), note: 60 };
        assert_eq!(midi_tab_pin(Some(any.clone()), PickStage::Input), Ok(any.to_id()));
        assert!(midi_tab_pin(Some(any), PickStage::Output).is_err());
        assert_eq!(midi_tab_pin(Some(one.clone()), PickStage::Output), Ok(one.to_id()));
        assert!(midi_tab_pin(None, PickStage::Input).is_err());
        // No cells: the board's walk has nothing to land on there.
        assert!(super::tab_cells(super::picker_cells(Default::default(), &[]), PickerTab::Midi).is_empty());
        assert_eq!(PickerTab::Midi.label(), "MIDI");
    }
}
