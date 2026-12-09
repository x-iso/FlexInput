use flexinput_core::SignalType;
use crate::{SinkPin, SourcePin};

macro_rules! sp {
    ($id:expr, $name:expr, $t:expr) => {
        SinkPin { id: $id, display_name: $name, signal_type: $t }
    };
}

macro_rules! op {
    ($id:expr, $name:expr, $t:expr) => {
        SourcePin { id: $id, display_name: $name, signal_type: $t }
    };
}

pub static XINPUT_SOURCE_PINS: &[SourcePin] = &[
    op!("rumble_strong", "Rumble Strong (large motor)", SignalType::Float),
    op!("rumble_weak",   "Rumble Weak (small motor)",   SignalType::Float),
];

pub static DS4_SOURCE_PINS: &[SourcePin] = &[
    op!("rumble_strong", "Rumble Strong",  SignalType::Float),
    op!("rumble_weak",   "Rumble Weak",    SignalType::Float),
    op!("lightbar_r",    "Lightbar R",     SignalType::Float),
    op!("lightbar_g",    "Lightbar G",     SignalType::Float),
    op!("lightbar_b",    "Lightbar B",     SignalType::Float),
];

/// DualSense feedback OUTPUTS a game can drive on the virtual pad: classic rumble
/// + lightbar (as DS4) PLUS the player/mic LEDs and both adaptive triggers. Pin
/// IDs match the physical DualSense's haptic INPUT pins (see
/// `flexinput_devices::layouts::dualsense_inputs`) so AutoMap / FEEDBACK_PAIRS
/// route each straight through to a real pad. All Float, normalized 0–1 the same
/// way the physical input pins expect (the read side rescales per pin).
pub static DUALSENSE_SOURCE_PINS: &[SourcePin] = &[
    op!("rumble_strong",      "Rumble Strong",            SignalType::Float),
    op!("rumble_weak",        "Rumble Weak",              SignalType::Float),
    op!("lightbar_r",         "Lightbar R",               SignalType::Float),
    op!("lightbar_g",         "Lightbar G",               SignalType::Float),
    op!("lightbar_b",         "Lightbar B",               SignalType::Float),
    op!("player_led",         "Player LED",               SignalType::Float),
    op!("mic_led",            "Mic LED",                  SignalType::Float),
    op!("trigger_r_mode",     "R.Trigger Mode",           SignalType::Float),
    op!("trigger_r_start",    "R.Trigger Start",          SignalType::Float),
    op!("trigger_r_end",      "R.Trigger End",            SignalType::Float),
    op!("trigger_r_strength", "R.Trigger Strength",       SignalType::Float),
    op!("trigger_r_freq",     "R.Trigger Freq",           SignalType::Float),
    op!("trigger_r_strength2", "R.Trigger Strength 2",    SignalType::Float),
    op!("trigger_r_period",   "R.Trigger Period",         SignalType::Float),
    op!("trigger_l_mode",     "L.Trigger Mode",           SignalType::Float),
    op!("trigger_l_start",    "L.Trigger Start",          SignalType::Float),
    op!("trigger_l_end",      "L.Trigger End",            SignalType::Float),
    op!("trigger_l_strength", "L.Trigger Strength",       SignalType::Float),
    op!("trigger_l_freq",     "L.Trigger Freq",           SignalType::Float),
    op!("trigger_l_strength2", "L.Trigger Strength 2",    SignalType::Float),
    op!("trigger_l_period",   "L.Trigger Period",         SignalType::Float),
];

/// A DualSense with USB audio adds the HD-rumble carrier it measures from the
/// haptic waveform a game streams to it: per side, the actuator signal's level
/// and its frequency. The pitch is on the WIDE scale (`automap::WIDE_HZ`, 40–2000
/// Hz) — the band `haptic_pcm` searches — NOT the pad's own 80–500, so a higher-
/// pitched pad downstream (a Switch Pro's table, a Steam Controller's grips) can
/// play what the game actually sent instead of having it re-read on this pad's
/// scale. What a game streams to a DualSense still sits in that pad's band, so in
/// practice these pins land near 80–500 Hz however they are scaled.
pub static DUALSENSE_USB_SOURCE_PINS: &[SourcePin] = &[
    op!("rumble_strong",      "Rumble Strong",            SignalType::Float),
    op!("rumble_weak",        "Rumble Weak",              SignalType::Float),
    op!("lightbar_r",         "Lightbar R",               SignalType::Float),
    op!("lightbar_g",         "Lightbar G",               SignalType::Float),
    op!("lightbar_b",         "Lightbar B",               SignalType::Float),
    op!("player_led",         "Player LED",               SignalType::Float),
    op!("mic_led",            "Mic LED",                  SignalType::Float),
    op!("trigger_r_mode",     "R.Trigger Mode",           SignalType::Float),
    op!("trigger_r_start",    "R.Trigger Start",          SignalType::Float),
    op!("trigger_r_end",      "R.Trigger End",            SignalType::Float),
    op!("trigger_r_strength", "R.Trigger Strength",       SignalType::Float),
    op!("trigger_r_freq",     "R.Trigger Freq",           SignalType::Float),
    op!("trigger_r_strength2", "R.Trigger Strength 2",    SignalType::Float),
    op!("trigger_r_period",   "R.Trigger Period",         SignalType::Float),
    op!("trigger_l_mode",     "L.Trigger Mode",           SignalType::Float),
    op!("trigger_l_start",    "L.Trigger Start",          SignalType::Float),
    op!("trigger_l_end",      "L.Trigger End",            SignalType::Float),
    op!("trigger_l_strength", "L.Trigger Strength",       SignalType::Float),
    op!("trigger_l_freq",     "L.Trigger Freq",           SignalType::Float),
    op!("trigger_l_strength2", "L.Trigger Strength 2",    SignalType::Float),
    op!("trigger_l_period",   "L.Trigger Period",         SignalType::Float),
    op!("hd_l_amp",           "HD Haptic L: Amplitude",   SignalType::Float),
    op!("hd_l_freq",          "HD Haptic L: Frequency",   SignalType::Float),
    op!("hd_r_amp",           "HD Haptic R: Amplitude",   SignalType::Float),
    op!("hd_r_freq",          "HD Haptic R: Frequency",   SignalType::Float),
];

pub static KEYMOUSE_DEFAULT_PINS: &[SinkPin] = &[
    // Modifier / special keys — always present, non-removable
    sp!("key_escape",  "Escape",  SignalType::Bool),
    sp!("key_shift",   "Shift",   SignalType::Bool),
    sp!("key_ctrl",    "Ctrl",    SignalType::Bool),
    sp!("key_alt",     "Alt",     SignalType::Bool),
    sp!("key_win",     "Win",     SignalType::Bool),
    // Mouse buttons
    sp!("mouse_left",    "LMB",              SignalType::Bool),
    sp!("mouse_right",   "RMB",              SignalType::Bool),
    sp!("mouse_middle",  "MMB",              SignalType::Bool),
    sp!("mouse_back",    "Mouse 4 (Back)",   SignalType::Bool),
    sp!("mouse_forward", "Mouse 5 (Forward)", SignalType::Bool),
    // Scroll (discrete Bool gates — one notch per off→on edge, however long held)
    sp!("scroll_up",    "Scroll Up",    SignalType::Bool),
    sp!("scroll_down",  "Scroll Down",  SignalType::Bool),
    sp!("scroll_left",  "Scroll Left",  SignalType::Bool),
    sp!("scroll_right", "Scroll Right", SignalType::Bool),
    // Analog scroll rate (Float; continuous variable-speed scroll). +Y up, +X right.
    sp!("scroll_y", "Scroll Y (rate)", SignalType::Float),
    sp!("scroll_x", "Scroll X (rate)", SignalType::Float),
    // Mouse axes (Float delta per frame; e.g. stick deflection → cursor speed)
    sp!("mouse",   "Mouse XY (delta)", SignalType::Vec2),
    sp!("mouse_x", "Mouse X (delta)",  SignalType::Float),
    sp!("mouse_y", "Mouse Y (delta)",  SignalType::Float),
    // Auto-map bus port — kept at this index so existing saved wires stay stable
    // (new pins are appended AFTER it, never before).
    sp!("automap_in", "Auto-Map", SignalType::AutoMap),
    // Absolute pointer MOVE (px displacement applied once, not a velocity) — the
    // trackpad path; robust to the async emit timing. Appended last on purpose.
    sp!("mouse_move",   "Mouse XY (move)", SignalType::Vec2),
    sp!("mouse_move_x", "Mouse X (move)",  SignalType::Float),
    sp!("mouse_move_y", "Mouse Y (move)",  SignalType::Float),
    // Smooth scroll RATE: like scroll_y/x (1.0 = the same notches per second)
    // but sent as hi-res wheel, not whole notches. +Y up, +X right.
    sp!("trackpad_scroll_y", "Smooth Scroll Y (rate)", SignalType::Float),
    sp!("trackpad_scroll_x", "Smooth Scroll X (rate)", SignalType::Float),
    // Scroll DISPLACEMENT in notches (fractions allowed), applied once like
    // mouse_move — the trackpad routing's two-finger scroll. +Y up, +X right.
    sp!("scroll_move_y", "Scroll Y (move)", SignalType::Float),
    sp!("scroll_move_x", "Scroll X (move)", SignalType::Float),
];

pub static XINPUT_SINK_PINS: &[SinkPin] = &[
    sp!("left_stick",    "Left Stick",        SignalType::Vec2),
    sp!("right_stick",   "Right Stick",       SignalType::Vec2),
    sp!("dpad",          "D-Pad",             SignalType::Vec2),
    sp!("left_stick_x",  "L.Stick X",         SignalType::Float),
    sp!("left_stick_y",  "L.Stick Y",         SignalType::Float),
    sp!("right_stick_x", "R.Stick X",         SignalType::Float),
    sp!("right_stick_y", "R.Stick Y",         SignalType::Float),
    sp!("left_trigger",  "L.Trigger (LT)",    SignalType::Float),
    sp!("right_trigger", "R.Trigger (RT)",    SignalType::Float),
    sp!("btn_south",     "A",                 SignalType::Bool),
    sp!("btn_east",      "B",                 SignalType::Bool),
    sp!("btn_west",      "X",                 SignalType::Bool),
    sp!("btn_north",     "Y",                 SignalType::Bool),
    sp!("btn_lb",        "LB",                SignalType::Bool),
    sp!("btn_rb",        "RB",                SignalType::Bool),
    sp!("btn_ls",        "LS (L.Stick Click)", SignalType::Bool),
    sp!("btn_rs",        "RS (R.Stick Click)", SignalType::Bool),
    sp!("btn_start",     "Start / Menu",      SignalType::Bool),
    sp!("btn_back",      "Back / View",       SignalType::Bool),
    sp!("btn_guide",     "Guide / Xbox",      SignalType::Bool),
    sp!("dpad_up",       "D-Pad Up",          SignalType::Bool),
    sp!("dpad_down",     "D-Pad Down",        SignalType::Bool),
    sp!("dpad_left",     "D-Pad Left",        SignalType::Bool),
    sp!("dpad_right",    "D-Pad Right",       SignalType::Bool),
    // Auto-map bus port — always last to avoid shifting existing pin indices.
    sp!("automap_in",    "Auto-Map",          SignalType::AutoMap),
];

/// The DualSense sink pin set, with `$extra` pins (the Edge's) placed just
/// before the Auto-Map port so it stays last.
macro_rules! dualsense_sink_pins {
    ($($extra:expr),* $(,)?) => { &[
    sp!("left_stick",    "Left Stick",           SignalType::Vec2),
    sp!("right_stick",   "Right Stick",          SignalType::Vec2),
    sp!("dpad",          "D-Pad",                SignalType::Vec2),
    sp!("left_stick_x",  "L.Stick X",            SignalType::Float),
    sp!("left_stick_y",  "L.Stick Y",            SignalType::Float),
    sp!("right_stick_x", "R.Stick X",            SignalType::Float),
    sp!("right_stick_y", "R.Stick Y",            SignalType::Float),
    sp!("left_trigger",  "L2 / LT (analog)",     SignalType::Float),
    sp!("right_trigger", "R2 / RT (analog)",     SignalType::Float),
    sp!("dpad_x",        "D-Pad X",              SignalType::Float),
    sp!("dpad_y",        "D-Pad Y",              SignalType::Float),
    sp!("btn_south",     "South (Cross/X)",      SignalType::Bool),
    sp!("btn_east",      "East (Circle/O)",      SignalType::Bool),
    sp!("btn_west",      "West (Square)",        SignalType::Bool),
    sp!("btn_north",     "North (Triangle)",     SignalType::Bool),
    sp!("btn_lb",        "LB / L1",              SignalType::Bool),
    sp!("btn_rb",        "RB / R1",              SignalType::Bool),
    sp!("btn_lt_dig",    "LT digital / L2",      SignalType::Bool),
    sp!("btn_rt_dig",    "RT digital / R2",      SignalType::Bool),
    sp!("btn_ls",        "LS (L.Stick Click)",   SignalType::Bool),
    sp!("btn_rs",        "RS (R.Stick Click)",   SignalType::Bool),
    sp!("btn_start",     "Start / Options",      SignalType::Bool),
    sp!("btn_back",      "Back / Create",        SignalType::Bool),
    sp!("btn_guide",     "Guide / PS",           SignalType::Bool),
    sp!("btn_touchpad",  "Touchpad Click",       SignalType::Bool),
    sp!("btn_mute",      "Mute",                 SignalType::Bool),
    sp!("dpad_up",       "D-Pad Up",             SignalType::Bool),
    sp!("dpad_down",     "D-Pad Down",           SignalType::Bool),
    sp!("dpad_left",     "D-Pad Left",           SignalType::Bool),
    sp!("dpad_right",    "D-Pad Right",          SignalType::Bool),
    sp!("gyro_x",        "Gyro X",               SignalType::Float),
    sp!("gyro_y",        "Gyro Y",               SignalType::Float),
    sp!("gyro_z",        "Gyro Z",               SignalType::Float),
    sp!("accel_x",       "Accel X",              SignalType::Float),
    sp!("accel_y",       "Accel Y",              SignalType::Float),
    sp!("accel_z",       "Accel Z",              SignalType::Float),
    // Touchpad axes — forwarded into the report when `active` is set (encoder
    // packs X/Y into the finger bytes; see hidmaestro encode_extended).
    sp!("touch1_x",      "Touch 1 X",            SignalType::Float),
    sp!("touch1_y",      "Touch 1 Y",            SignalType::Float),
    sp!("touch1_active", "Touch 1 Active",       SignalType::Bool),
    sp!("touch2_x",      "Touch 2 X",            SignalType::Float),
    sp!("touch2_y",      "Touch 2 Y",            SignalType::Float),
    sp!("touch2_active", "Touch 2 Active",       SignalType::Bool),
    // No battery sink: the virtual pad always reports full charge (a low
    // reported battery makes some hosts disable haptics). Battery remains a
    // SOURCE pin on physical devices.
    $($extra,)*
    sp!("automap_in",    "Auto-Map",             SignalType::AutoMap),
    ] };
}

pub static DUALSENSE_SINK_PINS: &[SinkPin] = dualsense_sink_pins!();

/// The DualSense Edge adds its two back buttons and two Fn buttons, on the
/// paddle pins in the order SDL reports them (back = first pair, Fn = second).
pub static DUALSENSE_EDGE_SINK_PINS: &[SinkPin] = dualsense_sink_pins!(
    sp!("btn_paddle_l1", "Left Back Button",     SignalType::Bool),
    sp!("btn_paddle_r1", "Right Back Button",    SignalType::Bool),
    sp!("btn_paddle_l2", "Left Fn",              SignalType::Bool),
    sp!("btn_paddle_r2", "Right Fn",             SignalType::Bool),
);

pub static DS4_SINK_PINS: &[SinkPin] = &[
    sp!("left_stick",    "Left Stick",           SignalType::Vec2),
    sp!("right_stick",   "Right Stick",          SignalType::Vec2),
    sp!("dpad",          "D-Pad",                SignalType::Vec2),
    sp!("left_stick_x",  "L.Stick X",            SignalType::Float),
    sp!("left_stick_y",  "L.Stick Y",            SignalType::Float),
    sp!("right_stick_x", "R.Stick X",            SignalType::Float),
    sp!("right_stick_y", "R.Stick Y",            SignalType::Float),
    sp!("left_trigger",  "L2 / LT (analog)",     SignalType::Float),
    sp!("right_trigger", "R2 / RT (analog)",     SignalType::Float),
    sp!("btn_south",     "South (Cross/X)",      SignalType::Bool),
    sp!("btn_east",      "East (Circle/O)",      SignalType::Bool),
    sp!("btn_west",      "West (Square)",        SignalType::Bool),
    sp!("btn_north",     "North (Triangle)",     SignalType::Bool),
    sp!("btn_lb",        "LB / L1",              SignalType::Bool),
    sp!("btn_rb",        "RB / R1",              SignalType::Bool),
    sp!("btn_lt_dig",    "LT digital / L2",      SignalType::Bool),
    sp!("btn_rt_dig",    "RT digital / R2",      SignalType::Bool),
    sp!("btn_ls",        "LS (L.Stick Click)",   SignalType::Bool),
    sp!("btn_rs",        "RS (R.Stick Click)",   SignalType::Bool),
    sp!("btn_start",     "Start / Options",      SignalType::Bool),
    sp!("btn_back",      "Back / Share",         SignalType::Bool),
    sp!("btn_guide",     "Guide / PS",           SignalType::Bool),
    sp!("btn_touchpad",  "Touchpad Click",       SignalType::Bool),
    sp!("dpad_up",       "D-Pad Up",             SignalType::Bool),
    sp!("dpad_down",     "D-Pad Down",           SignalType::Bool),
    sp!("dpad_left",     "D-Pad Left",           SignalType::Bool),
    sp!("dpad_right",    "D-Pad Right",          SignalType::Bool),
    sp!("gyro_x",        "Gyro X",               SignalType::Float),
    sp!("gyro_y",        "Gyro Y",               SignalType::Float),
    sp!("gyro_z",        "Gyro Z",               SignalType::Float),
    sp!("accel_x",       "Accel X",              SignalType::Float),
    sp!("accel_y",       "Accel Y",              SignalType::Float),
    sp!("accel_z",       "Accel Z",              SignalType::Float),
    // Touchpad axes — forwarded into the report when `active` is set (encoder
    // packs X/Y into the finger bytes; see hidmaestro encode_extended).
    sp!("touch1_x",      "Touch 1 X",            SignalType::Float),
    sp!("touch1_y",      "Touch 1 Y",            SignalType::Float),
    sp!("touch1_active", "Touch 1 Active",       SignalType::Bool),
    sp!("touch2_x",      "Touch 2 X",            SignalType::Float),
    sp!("touch2_y",      "Touch 2 Y",            SignalType::Float),
    sp!("touch2_active", "Touch 2 Active",       SignalType::Bool),
    // Auto-map bus port — always last to avoid shifting existing pin indices.
    sp!("automap_in",    "Auto-Map",             SignalType::AutoMap),
];

#[cfg(test)]
mod tests {
    use super::*;
    use flexinput_core::automap::FEEDBACK_OUTLET_PINS;

    /// Every virtual pad's feedback source pins, by name.
    const ALL_SOURCE_PINS: &[(&str, &[SourcePin])] = &[
        ("XINPUT", XINPUT_SOURCE_PINS),
        ("DS4", DS4_SOURCE_PINS),
        ("DUALSENSE", DUALSENSE_SOURCE_PINS),
        ("DUALSENSE_USB", DUALSENSE_USB_SOURCE_PINS),
    ];

    /// The Feedback Control module taps its outlets out of `FEEDBACK_OUTLET_PINS`
    /// (core), which must be the union of what every virtual pad publishes here.
    /// A source pin missing there is a game signal no sub-patch can reach — device
    /// pins aren't visible inside one, which is the whole reason the module exists.
    #[test]
    fn feedback_outlet_union_covers_every_source_pin() {
        let taps: std::collections::HashSet<&str> = FEEDBACK_OUTLET_PINS.iter().map(|p| p.id).collect();
        for (pad, pins) in ALL_SOURCE_PINS {
            for pin in *pins {
                assert!(
                    taps.contains(pin.id),
                    "{pad} source pin `{}` has no Feedback Control outlet — add it to \
                     FEEDBACK_OUTLET_PINS in crates/core/src/automap.rs",
                    pin.id,
                );
            }
        }
        // And the other way: an outlet no virtual pad publishes would be a tap that
        // can only ever read nothing.
        let published: std::collections::HashSet<&str> = ALL_SOURCE_PINS
            .iter().flat_map(|(_, pins)| pins.iter().map(|p| p.id)).collect();
        for pin in FEEDBACK_OUTLET_PINS {
            assert!(published.contains(pin.id), "{}", pin.id);
        }
    }

    /// A Feedback Control node's wires sit on its outlet pins BY POSITION, so the
    /// list only ever grows at the end: the taps it has always had stay put.
    #[test]
    fn feedback_outlet_pins_are_append_only() {
        const FIRST_TAPS: [&str; 5] = [
            "rumble_strong", "rumble_weak", "lightbar_r", "lightbar_g", "lightbar_b",
        ];
        for (i, id) in FIRST_TAPS.iter().enumerate() {
            assert_eq!(FEEDBACK_OUTLET_PINS.get(i).map(|p| p.id), Some(*id), "outlet {i} moved");
        }
    }
}
