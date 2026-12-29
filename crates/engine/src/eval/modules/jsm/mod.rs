//! JSM Config module (`module.jsm`): a JoyShockMapper config, applied to the
//! AutoMap bus with JSM's own rules.
//!
//! The config text is the only source of truth. It is compiled ([`parse`]) into
//! bindings plus a status for every line, and run by the button state machines
//! ([`bind`]); [`names`] holds JSM's vocabulary and what it is on our bus.
//!
//! Deliberately NOT a front-end for the Remapper: JSM's press rules, timings and
//! chord layering are its own, and this module implements them directly. See
//! `docs/JSM_MODULE_PLAN.md` for the scope and the phase order.

mod aim;
mod analog;
mod bind;
mod cal;
mod catalogue;
mod cc;
mod cursor;
mod eval;
mod feedback;
mod help;
mod knobs;
mod midi;
mod motion;
mod names;
mod pad;
mod parse;
mod touch;

#[cfg(test)]
mod tests;

pub(crate) use eval::{jsm_publish, JsmState};
// RWS Aim's 360° sweep follows a circled flick stick the same way.
pub(crate) use cal::Flick as CalFlick;
// The 3DOF module's Player and World are JSM's PLAYER_TURN and WORLD_TURN: the
// same maths, not a copy of it.
pub(crate) use motion::{gravity_space as jsm_gravity_space, Gravity as JsmGravity, JsmGyro};
/// The gyro space a config aims with, named for the mappings preview's readout.
pub use motion::Space as JsmSpace;

// Read by the calibration widget: where the sweep's measurement lands. And by
// the Tune panel's graph: where the speed its curve was read at lands.
pub use eval::{cal_deg_out as jsm_cal_deg_out, cal_peak_out as jsm_cal_peak_out,
    curve_dps_out as jsm_curve_dps_out, gyro_aim_out as jsm_gyro_aim_out,
    gyro_lean_out as jsm_gyro_lean_out,
    gyro_pointer_out as jsm_gyro_pointer_out,
    gyro_view_out as jsm_gyro_view_out,
    rotation_out as jsm_rotation_out, JSM_MACROS_PARAM, JSM_MACRO_OUTS_PARAM};

// The UI pauses the config's typing while its editor has focus.
pub use eval::{jsm_editor_focus, set_jsm_editor_focus};

// The editor compiles the text it is showing to put a status on every line, so
// the parser's surface is public — the run-time side stays crate-internal.
pub use cursor::{clamped as jsm_cursor_clamped, delete as jsm_cursor_delete,
    insert_line as jsm_insert_line, insert_slot as jsm_insert_slot, SLOT as JSM_SLOT,
    line_count as jsm_line_count, line_span as jsm_line_span,
    moved as jsm_cursor_moved, replace as jsm_cursor_replace,
    selection as jsm_selection, tokens_at as jsm_tokens_at, Cursor as JsmCursor,
    Token as JsmToken, TokenKind as JsmTokenKind};
pub use catalogue::{bindings as jsm_bindings, catalogue as jsm_catalogue, fi_tag as jsm_fi_tag,
    input_names_by_pin as jsm_input_names_by_pin, names_by_pin as jsm_names_by_pin,
    insert_pick as jsm_insert_pick, value_options as jsm_value_options,
    cycle_value as jsm_cycle_value,
    kinds_at as jsm_kinds_at, Item as JsmItem, Kind as JsmKind,
    State as JsmSupportState};
pub use knobs::{feel_of as jsm_feel_of, rotation_of as jsm_rotation_of, knobs as jsm_knobs, scrub as jsm_scrub_number,
    line_of as jsm_setting_line, set_setting as jsm_set_setting,
    inert_reason as jsm_inert_reason, setting_of_line as jsm_setting_of_line,
    line_inert_reason as jsm_line_inert_reason,
    set_knob_part as jsm_set_knob_part, toggle_pair as jsm_toggle_pair,
    key_setting as jsm_knob_key_setting, pairable as jsm_pairable,
    replace_word as jsm_replace_word,
    sens_curve as jsm_sens_curve,
    sens_curve_warped as jsm_sens_curve_warped,
    set_knob as jsm_set_knob, CurvePoint as JsmCurvePoint, Feel as JsmFeel, Hand as JsmHand,
    Knob as JsmKnob};
// A pad's default trigger effect (the Calibration window) speaks JSM's effects:
// its picker reads the same table, and the engine encodes it the same way.
pub use feedback::{effect_orderings as jsm_effect_orderings, effect_params as jsm_effect_params,
    effect_pins as jsm_effect_pins, settle_effect_values as jsm_settle_effect_values,
    EffectParam as JsmEffectParam, TRIGGER_PINS as JSM_TRIGGER_PINS};
// The editor's "MIDI…" row writes what a MIDI picker built as a config name.
pub use midi::tag_for_pin as jsm_midi_tag;
pub use pad::Dest as JsmGyroDest;
pub use parse::{at_names as jsm_at_names, at_name_spans as jsm_at_name_spans, compile_full as jsm_compile_full, compile_with as jsm_compile, note_inputs_this_pad_lacks as jsm_note_missing_inputs,
    Compiled as JsmConfig, LineInfo as JsmLineInfo, LineStatus as JsmLineStatus};

// ── The mappings preview's reading of a compiled config ───────────────
//
// A JSM's mappings live in the config text, not a card list, so the
// preview asks the compiler: each binding as the bus pins its trigger
// reads and the destinations its steps hold.
use names::{Btn, BtnSource, Out, StickId};
use parse::Compiled;

/// A destination in a JSM binding's preview.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum JsmOut {
    /// A bus pin held (or pulsed) while the binding is on.
    Pin(String),
    /// One short line naming a non-pin effect (gyro, flick, rumble,
    /// a command, a setting, a config tab).
    Text(String),
}

/// The gyro space a config text aims with — a compile of the text for one
/// display fact, used by the mappings preview and the Tune panel to decide
/// what the sphere's pointer rides (Orient: the camera's aim; every other
/// space: the pad's own heading). The config's tabs are not carried in the
/// text, and only a `SET_…` in another tab could ever move `GYRO_SPACE`, so
/// compiling the active tab alone answers the question the picture asks.
pub fn jsm_space_of_text(text: &str) -> motion::Space {
    parse::compile_with(text, &[]).motion.space
}

/// The compiled config's bindings, per trigger: `(bus pins, display sources,
/// destinations)`. A trigger nothing on the bus carries (motion, lean, MIDI
/// in, a macro, an absent name) rides no pin's chip, so it comes back with no
/// pins and the caller drops it. Chord members all ride: the preview shows
/// the chord on every member's pin, as it does for any card's chord.
///
/// The display sources run parallel to the bus pins, and say the same thing
/// except for a stick direction: `Lup` reads the bus's one `left_stick` pin,
/// and its display name is `left_stick_up` - the glyph the icon table has,
/// so a mapping of one direction of the stick shows that direction's picture
/// rather than the bare stick.
///
/// An analog trigger rides its DIGITAL pin's name: JSM's `ZR` fires on the
/// press, and the preview's trigger grouping puts a digital press on the
/// analog trigger's chip as a `digital` section.
pub fn jsm_maps(cfg: &Compiled) -> Vec<(Vec<String>, Vec<String>, Vec<JsmOut>)> {
    let mut out = Vec::new();
    for b in &cfg.bindings {
        let mut ins: Vec<String> = Vec::new();
        let mut src: Vec<String> = Vec::new();
        for btn in b.trigger.buttons() {
            let pins = jsm_trigger_pins(btn);
            let names = jsm_trigger_src(btn);
            for (p, s) in pins.into_iter().zip(names) {
                if !ins.contains(&p) {
                    ins.push(p);
                    src.push(s);
                }
            }
        }
        if ins.is_empty() {
            continue;
        }
        let mut outs: Vec<JsmOut> = Vec::new();
        for st in &b.steps {
            if let Some(o) = jsm_step_out(&st.out) {
                if !outs.contains(&o) {
                    outs.push(o);
                }
            }
        }
        out.push((ins, src, outs));
    }
    out
}

/// The bus pins a JSM button reads: its own pin, and for an aliased
/// control both names (SDL's Misc slot and the pad's own word for it),
/// so the caller's published-pin filter keeps the one this pad reports.
fn jsm_trigger_pins(btn: Btn) -> Vec<String> {
    use BtnSource as S;
    match btn.source() {
        S::Pin(p) => vec![p.to_string()],
        S::Trigger { digital, .. } => vec![digital.to_string()],
        S::TriggerFull { analog } => vec![analog.to_string()],
        S::Either(_, second) => vec![second.to_string()],
        S::Aliased(misc, own) => vec![misc.to_string(), own.to_string()],
        S::Stick { stick, .. } => vec![
            match stick {
                StickId::Left => "left_stick",
                StickId::Right => "right_stick",
            }
            .to_string(),
        ],
        S::Touch | S::TouchZone { .. } => vec!["touch1_xy".to_string()],
        _ => Vec::new(),
    }
}

/// The glyph name a JSM button draws under: the bus pin it reads, except for
/// a stick direction, which names the direction the icon table draws. The
/// ring (any deflection) has no direction to show, and keeps the stick.
fn jsm_trigger_src(btn: Btn) -> Vec<String> {
    use names::Dir as D;
    use BtnSource as S;
    match btn.source() {
        S::Stick { stick, dir } => {
            let base = match stick {
                StickId::Left => "left_stick",
                StickId::Right => "right_stick",
            };
            match dir {
                D::Up => vec![format!("{base}_up")],
                D::Down => vec![format!("{base}_down")],
                D::Left => vec![format!("{base}_left")],
                D::Right => vec![format!("{base}_right")],
                D::Ring => vec![base.to_string()],
            }
        }
        _ => jsm_trigger_pins(btn),
    }
}

/// The destination a step holds: a pin the bus carries, or the short words
/// for what it does otherwise.
fn jsm_step_out(out: &Out) -> Option<JsmOut> {
    match out {
        Out::Pin(p) | Out::Pulse(p) => Some(JsmOut::Pin(p.clone())),
        Out::Gyro(a) => Some(JsmOut::Text(format!("Gyro {a:?}"))),
        Out::Calibrate => Some(JsmOut::Text("Gyro calibrate".into())),
        Out::Flick { deg, .. } => Some(JsmOut::Text(format!("Flick {deg:.0}°"))),
        Out::Rumble { .. } => Some(JsmOut::Text("Rumble".into())),
        Out::Command(c) => Some(JsmOut::Text(format!("command {c}"))),
        Out::Set { name, value } => Some(JsmOut::Text(format!("{name} = {value}"))),
        Out::Layer(name) => Some(JsmOut::Text(format!("tab {name}"))),
        Out::Midi(m) => Some(JsmOut::Text(format!("MIDI {}", m.spell()))),
        Out::Bend { .. } => Some(JsmOut::Text("MIDI bend".into())),
        Out::Reset => Some(JsmOut::Text("reset mappings".into())),
        Out::None | Out::Unsupported { .. } => None,
    }
}
