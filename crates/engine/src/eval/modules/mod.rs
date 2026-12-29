//! Per-module evaluators — one file per FlexInput module that needs graph
//! state, plus the helpers they share.
//!
//! Each is called from BOTH `eval_graph_tick` and `eval_subgraph`, which is
//! why they live here rather than inside either: the two dispatches must stay
//! identical, and a shared callee is what enforces that.

use super::*;

mod area_mapper;
mod automap_curve;
mod automap_math;
mod gravity;
mod gyro3dof;
mod jsm;
mod lean;
mod map_action;
mod menu;
mod pad_press;
mod remapper;
mod remapper_hold_back;
mod rws;
mod shared;
mod stick_rotation;
mod touch_zones;

// The param names and helpers are read by the UI too.
pub use area_mapper::*;
pub(crate) use automap_curve::*;
// The param names, the op list and the per-pin op are read by the UI too
// (the header dropdown, the body and the Value pin's label).
pub use automap_math::{
    automap_math_op, automap_math_op_glyph, automap_math_op_label, AUTOMAP_MATH_ID,
    AUTOMAP_MATH_OP_PARAM, AUTOMAP_MATH_OPS, AUTOMAP_MATH_OUT_WIRED_PARAM,
};
pub(crate) use automap_math::eval_automap_math_node;
// JSM's own gravity estimate, for everything that measures against gravity.
pub(crate) use gravity::{GravityFusion, NoseAim, GRAVITY_FUSION_LEN, NOSE_AIM_LEN};
pub(crate) use gyro3dof::*;
pub use gyro3dof::{edge_turn_preview, GYRO_AIM_OUT, GYRO_VIEW_OUT};
pub(crate) use jsm::*;
// Read by the UI to compile the config text it is showing.
pub use jsm::{jsm_at_names, jsm_at_name_spans, jsm_bindings, jsm_catalogue, jsm_compile, jsm_compile_full, jsm_fi_tag, jsm_maps, jsm_space_of_text, JsmOut, JsmSpace, JsmGyroDest,
    jsm_input_names_by_pin,
    jsm_names_by_pin, jsm_cursor_clamped, jsm_cursor_delete,
    jsm_insert_line, jsm_insert_pick, jsm_insert_slot, jsm_kinds_at, JSM_SLOT,
    jsm_value_options, jsm_cycle_value,
    jsm_cursor_moved, jsm_cursor_replace, jsm_editor_focus, jsm_feel_of, jsm_rotation_of, jsm_knobs,
    jsm_line_count, jsm_line_span, jsm_scrub_number,
    jsm_selection, jsm_tokens_at, JsmCursor, JsmToken, JsmTokenKind,
    jsm_note_missing_inputs, jsm_midi_tag,
    jsm_effect_orderings, jsm_effect_params, jsm_effect_pins, jsm_settle_effect_values,
    JsmEffectParam, JSM_TRIGGER_PINS,
    jsm_sens_curve, jsm_sens_curve_warped, jsm_set_knob, jsm_set_setting, jsm_setting_line,
    jsm_cal_deg_out, jsm_cal_peak_out, jsm_curve_dps_out, jsm_gyro_aim_out, jsm_gyro_lean_out, jsm_gyro_pointer_out, jsm_gyro_view_out, jsm_rotation_out, JSM_MACROS_PARAM, JSM_MACRO_OUTS_PARAM,
    jsm_set_knob_part, jsm_toggle_pair, jsm_knob_key_setting, jsm_pairable, jsm_replace_word,
    jsm_inert_reason, jsm_setting_of_line, jsm_line_inert_reason,
    set_jsm_editor_focus, JsmConfig, JsmCurvePoint, JsmFeel,
    JsmHand, JsmItem, JsmKind, JsmKnob, JsmLineInfo, JsmLineStatus, JsmSupportState};
pub(crate) use lean::*;
pub(crate) use map_action::*;
pub(crate) use menu::*;
// The per-zone border-cross haptics table, which the Menu's body edits.
pub use menu::MENU_ZONE_HAPTICS_KEY;
pub(crate) use remapper::*;
pub(crate) use remapper_hold_back::*;
// Read by the UI to decide when a card offers its "in order" toggle.
pub use remapper_hold_back::in_order_applies;
pub(crate) use rws::*;
// Where the calibration readouts land, read by the UI's measure widget.
pub use rws::{
    rws_cal_deg_out, rws_cal_peak_out, rws_map_gyro_out, rws_flick_mode, rws_flick_release_floor, rws_flick_stick, rws_flick_view,
    rws_flick_view_out, RwsFlickView, RwsGesture, RWS_GESTURE_OUT,
};
// The param names and live-output slots are read by the UI too; the JSM module
// shares the rotation itself.
pub use stick_rotation::*;
pub(crate) use touch_zones::*;
// The trackball's friction and haptic tick card keys, which the zone's body edits, and
// the per-pad table of a zone's border-cross haptics.
pub use touch_zones::{TZ_FRICTION_KEY, TZ_TICK_DENSITY_KEY, TZ_TICK_KEY, TZ_TICK_SOFT_KEY, TZ_ZONE_HAPTICS1_KEY, TZ_ZONE_HAPTICS_KEY};
mod trackball;
// A card reading a trackpad's press: its keys are the card bodies' too.
pub use pad_press::{
    PadPressState, PRESS_SOFT_KEY, PRESS_STEPS_DEFAULT, PRESS_STEPS_KEY, PRESS_STEPS_MAX, PRESS_STEPS_MIN,
    PRESS_TICK_CURVE_KEY, PRESS_TICK_KEY,
};
pub(crate) use pad_press::{
    pad_clicked, play_press_ticks, press_pads, press_side, ClickPoint, PadPress, PressTicks, FEEDBACK_PAD_PRESS,
    OWN_PINS, PASSED_PINS,
};
// The friction's and the tick density's ranges are the bodies' too.
pub use trackball::{
    TRACKBALL_FRICTION_DEFAULT, TRACKBALL_FRICTION_MAX, TRACKBALL_FRICTION_MIN, TRACKBALL_TICK_DENSITY_DEFAULT,
    TRACKBALL_TICK_DENSITY_MAX, TRACKBALL_TICK_DENSITY_MIN,
};
pub(crate) use trackball::{
    flick_follow, motion_travel, pad_motion, trackball_let_go, trackball_roll, trackball_tick,
    BALL_SLOTS, FLICK_SLOTS, MOTION_PER_WIDTH_S,
};
// `shared` carries `pin_is_analog_input`, which the UI reads through
// `flexinput_engine::eval::` — so this glob stays public.
pub use shared::*;
