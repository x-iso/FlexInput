//! Remapper-family shared helpers: upstream device resolution, pressed-set
//! capture, chip/chord painting, skin resolution, press-mode glyphs.

use super::*;







// ── Remapper body ────────────────────────────────────────────────────────────
//
// State (persisted in node.params, all serde_json values):
//
//   ui_phase       : "idle" | "capturing" | "ready_to_learn" | "learning"
//   draft_input    : Array<String> (canonical AutoMap pin IDs)
//   draft_output   : Array<String>
//   mappings       : Array<{ in: Array<String>, out: Array<String> }>
//   skin           : "auto" | "xbox" | "playstation" | "switchpro" | "kbm"
//   _pressed_prev  : Array<String> (internal: last frame's pressed set)
//
// Capture algorithm (max-simultaneous-set, latched on full release):
//   1. Build pressed_now from live_signals filtered by the upstream device id.
//   2. While pressed_prev was empty, a new press starts a fresh burst:
//        - If draft was already latched from a previous burst, replace it.
//        - Otherwise begin accumulating into draft.
//   3. Within a burst, draft |= pressed_now (so we capture the peak combo).
//   4. On full release (pressed_now empty, draft non-empty), latch: advance
//      phase to ready_to_learn for input or capture-done for output.

/// Resolve the device id at the other end of an AutoMap input pin. Returns the
/// `device_id` param string of the directly-upstream `device.source` node, or
/// None if the pin is unwired / upstream is not a device source.
///
/// Walks at most one hop. Cross-subpatch and collector/fork chains are not
/// followed here — for the Remapper's capture UX the common case is
/// `Device → Remapper`. More complex topologies can be added later by reusing
/// the engine-side `find_automap_device_rec` from app.rs.
pub(crate) fn remapper_upstream_device_id(
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    input_idx: usize,
    automap_parent: Option<&AutomapGlowParent<'_>>,
) -> Option<String> {
    let pin = snarl.in_pin(InPinId { node: node_id, input: input_idx });
    let src = *pin.remotes.first()?;
    crate::app::find_automap_device_id_for_viewer(snarl, src, automap_parent)
}

/// Every device the AutoMap input `input_idx` draws from — see
/// `find_automap_device_ids_for_viewer`: one, or all of a Combiner's ports.
pub(crate) fn remapper_upstream_device_ids(
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    input_idx: usize,
    automap_parent: Option<&AutomapGlowParent<'_>>,
) -> Vec<String> {
    let pin = snarl.in_pin(InPinId { node: node_id, input: input_idx });
    let Some(&src) = pin.remotes.first() else { return Vec::new() };
    crate::app::find_automap_device_ids_for_viewer(snarl, src, automap_parent)
}

/// What those devices hold down right now, each read its own way: a pad's
/// pressed pins, a MIDI port's sounding notes and moving knobs. Merged, so a
/// chord can span a pad and a keyboard behind one Combiner.
pub(crate) fn remapper_upstream_pressed_now(
    ui: &egui::Ui,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    devs: &[String],
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for dev in devs {
        for p in remapper_pressed_now(live_signals, dev)
            .into_iter()
            .chain(remapper_midi_pressed_now(ui, live_signals, dev))
        {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// Hold gamepad UI-nav inert (`widgets::hold_nav_for_capture`) while `node_id`
/// has its one-shot nav capture armed (`armed_key`) in one of `capture_phases`
/// (`phase_key`) AND the pad it captures from is the one driving nav. Call AFTER
/// the action row: it reads the node's FINAL state for the frame, so a Learn
/// armed this frame holds nav from the very next nav pass, and a latch / Stop /
/// Clear / Add that disarms releases it.
pub(crate) fn remapper_hold_nav_while_capturing(
    ctx: &egui::Context,
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    nav_active_for_device: bool,
    armed_key: &str,
    phase_key: &str,
    capture_phases: &[&str],
) {
    if !nav_active_for_device {
        return;
    }
    let Some(n) = snarl.get_node(node_id) else { return };
    let armed = n.params.get(armed_key).and_then(|v| v.as_bool()).unwrap_or(false);
    let phase = n.params.get(phase_key).and_then(|v| v.as_str()).unwrap_or("idle");
    if armed && capture_phases.contains(&phase) {
        crate::widgets::hold_nav_for_capture(ctx);
    }
}

/// Read which canonical AutoMap pins are currently asserted (Bool == true)
/// for the given upstream device id.
pub(crate) fn remapper_pressed_now(
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    dev_id: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    // Prefer the ANALOG trigger over the digital L2/R2 button when the pad exposes
    // it: a PS/Xbox pad fires `btn_lt_dig`/`btn_rt_dig` WHENEVER the trigger is
    // pulled (alongside the analog axis), which would otherwise always win the
    // capture and rob the mapping of its analog value + response curve. Keyed on
    // whether the analog pin is actually present (digital-only pads like the Switch
    // Pro have none, so they keep capturing the digital button — their only signal).
    let has = |pin: &str| live_signals.contains_key(&(dev_id.to_string(), pin.to_string()));
    let lt_analog = has("left_trigger");
    let rt_analog = has("right_trigger");
    // "Ignore capacitive touch in Learn": this is the capture's whole view of the
    // pad, and the rest of the UI sees these pins as they are.
    let muted = live_signals
        .get(&(dev_id.to_string(), am_canon::CAPACITIVE_LEARN_MUTE_PIN.to_string()))
        .map_or(0, |s| s.as_float() as u8);
    for ap in am_canon::ALL_PINS {
        if ap.signal_type != SignalType::Bool { continue; }
        if am_canon::capacitive_pins(muted).any(|p| p == ap.id) { continue; }
        // Touch-active pins are canonical (Splitter/Collector use them) but
        // suppressed in Remapper Learn — the zone synthesis below already
        // expresses the same information as touch_left/center/right.
        if ap.id == "touch1_active" || ap.id == "touch2_active" { continue; }
        // A Joy-Con 2 resting on a desk holds its sensor contact on for ever,
        // and Learn only latches once everything is let go — so it would never
        // finish, and an armed capture holds gamepad nav. Chosen, not learned.
        if ap.id == crate::kbm_picker::OPTICAL_CONTACT { continue; }
        if ap.id == "btn_lt_dig" && lt_analog { continue; }
        if ap.id == "btn_rt_dig" && rt_analog { continue; }
        // btn_touchpad is conditionally suppressed below: when a finger is
        // on the pad during a click, the specific-zone pin is the right
        // capture target; when there is no finger, the bare click stands as
        // a "click anywhere" mapping.
        if ap.id == "btn_touchpad" { continue; }
        if let Some(sig) = live_signals.get(&(dev_id.to_string(), ap.id.to_string())) {
            if sig.as_bool() {
                out.push(ap.id.to_string());
            }
        }
    }
    // A raw pad's own button ports (`extra:` pins) — the controls its layout
    // kept apart because no gamepad button fits them.
    if flexinput_core::raw_pad::is_raw_device_id(dev_id) {
        let mut extras: Vec<String> = live_signals.iter()
            .filter(|((d, pin), sig)| d == dev_id
                && flexinput_core::raw_pad::is_extra_pin(pin)
                && matches!(sig, Signal::Bool(true)))
            .map(|((_, pin), _)| pin.clone())
            .collect();
        extras.sort();
        out.extend(extras);
    }
    // Synthetic stick-cardinal pins. Mirror of the rule in
    // `flexinput_engine::eval::derive_stick_cardinals` so what Learn captures
    // matches what the eval engine will trigger on.
    const T_CARDINAL: f32 = 0.5;
    const T_DIAGONAL: f32 = 0.4;
    const DOM: f32 = 1.5;
    for (xpin, ypin, up, down, left, right) in [
        ("left_stick_x",  "left_stick_y",
         "left_stick_up",  "left_stick_down",
         "left_stick_left", "left_stick_right"),
        ("right_stick_x", "right_stick_y",
         "right_stick_up", "right_stick_down",
         "right_stick_left", "right_stick_right"),
    ] {
        let read = |pin: &str| -> f32 {
            live_signals
                .get(&(dev_id.to_string(), pin.to_string()))
                .map(|s| match s {
                    Signal::Float(v) => *v,
                    Signal::Vec2(v) => v.x,
                    _ => 0.0,
                })
                .unwrap_or(0.0)
        };
        let x = read(xpin);
        let y = read(ypin);
        let ax = x.abs();
        let ay = y.abs();
        let diagonal = ax > T_DIAGONAL && ay > T_DIAGONAL;
        if diagonal && x >  T_DIAGONAL
            || x >  T_CARDINAL && (ay < T_CARDINAL ||  x >  DOM * ay) { out.push(right.to_string()); }
        if diagonal && x < -T_DIAGONAL
            || x < -T_CARDINAL && (ay < T_CARDINAL || -x >  DOM * ay) { out.push(left.to_string()); }
        if diagonal && y >  T_DIAGONAL
            || y >  T_CARDINAL && (ax < T_CARDINAL ||  y >  DOM * ax) { out.push(up.to_string()); }
        if diagonal && y < -T_DIAGONAL
            || y < -T_CARDINAL && (ax < T_CARDINAL || -y >  DOM * ax) { out.push(down.to_string()); }
    }
    // Analog triggers. `left_trigger`/`right_trigger` are Float pins (skipped by
    // the Bool loop above), so Learn would otherwise never capture an analog
    // trigger — leaving it un-mappable as an analog input (no response curve /
    // activation threshold). When the analog pin exists, capture it once pulled past
    // a threshold (matching the stick-cardinal treatment); the digital L2/R2 button
    // was suppressed above so this analog capture is the sole one. Digital-only pads
    // (Switch Pro) have no analog pin here and kept their digital button instead.
    const T_TRIGGER: f32 = 0.5;
    for (analog, present) in [("left_trigger", lt_analog), ("right_trigger", rt_analog)] {
        if !present { continue; }
        let v = live_signals.get(&(dev_id.to_string(), analog.to_string()))
            .map(|s| s.as_float()).unwrap_or(0.0);
        if v > T_TRIGGER { out.push(analog.to_string()); }
    }
    out
}

/// Every pin that presses a click on a controller with two trackpads: the left
/// pad's, and the right's under the name its reader gives it — the pad's own
/// `btn_touchpad2` off its raw reports, SDL's `btn_misc2` through SDL. Mirrors
/// `touchzones::field_click_pins` for both fields.
pub(crate) const TWO_PAD_CLICKS: &[&str] = &["btn_touchpad", "btn_touchpad2", "btn_misc2"];

/// Whether `dev` has two touchpads of its own (a Steam Controller, which says so
/// with `automap::TOUCH_PADS_PIN`), rather than one with two fingers on it.
pub(crate) fn has_two_pads(
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    dev: Option<&str>,
) -> bool {
    dev.is_some_and(|d| live_signals.contains_key(&(d.to_string(), am_canon::TOUCH_PADS_PIN.to_string())))
}

/// Learn on a pad with two touchpads: each pad as a whole, its click, else its
/// touch, onto `pressed`. (The right pad's click comes with the other buttons
/// already, under the pad's own name or — read through SDL — as Misc 2.) False,
/// and nothing added, for a pad with one touchpad, which Learn reads by zone.
pub(crate) fn learn_two_pads(
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    dev: Option<&str>,
    pressed: &mut Vec<String>,
) -> bool {
    if !has_two_pads(live_signals, dev) {
        return false;
    }
    let Some(dev) = dev else { return false };
    let on = |pin: &str| live_signals.get(&(dev.to_string(), pin.to_string())).is_some_and(|s| s.as_bool());
    for (field, touch) in [(0, "touch1_active"), (1, "touch2_active")] {
        let click = flexinput_core::touchzones::field_click_pins(field)
            .iter().find(|p| on(p));
        let pin = match click {
            Some(p) => *p,
            None if on(touch) => touch,
            None => continue,
        };
        if !pressed.iter().any(|p| p == pin) {
            pressed.push(pin.to_string());
        }
    }
    true
}

/// The touch pins Learn treats as passing — a finger moves between them, and a
/// click takes over from them: a touchpad's three zones, and a two-pad
/// controller's pads touched.
pub(crate) fn learn_touch_transient(p: &str) -> bool {
    matches!(p, "touch_left" | "touch_center" | "touch_right" | "touch1_active" | "touch2_active")
}

/// A MIDI value has to MOVE to count as pressed, and this is how long it counts
/// for afterwards. A knob left at two thirds is not a held button — without
/// this, Learn would latch every resting fader on the controller at once.
const MIDI_MOVE_HOLD: f64 = 0.3;
/// Smaller than one step of a 7-bit controller, so a single click of a knob
/// registers. MIDI is quantised, so there is no noise to reject.
const MIDI_MOVE_DELTA: f32 = 1.0 / 254.0;

/// Which MIDI pins of `dev_id` count as pressed right now.
///
/// Notes and pulses (program change, transport, SysEx) count while asserted.
/// Continuous controls — CC, bend, pressure, aftertouch — count only while
/// MOVING: their last value and the time it last changed are kept in egui temp
/// memory per device, and a pin counts for [`MIDI_MOVE_HOLD`] after its last
/// change. That is what lets the Remapper's latch-on-release capture work
/// unchanged for a knob, which never "releases".
///
/// Empty for a device that isn't a MIDI port.
pub(crate) fn remapper_midi_pressed_now(
    ui: &egui::Ui,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    dev_id: &str,
) -> Vec<String> {
    use flexinput_core::midi;
    if !dev_id.starts_with("midi_in:") {
        return Vec::new();
    }
    let now = ui.input(|i| i.time);
    let key = egui::Id::new(("midi_activity", dev_id));
    let mut seen: std::collections::HashMap<String, (f32, f64)> =
        ui.ctx().data(|d| d.get_temp(key)).unwrap_or_default();

    let mut out = Vec::new();
    for ((dev, pin), sig) in live_signals.iter() {
        if dev != dev_id {
            continue;
        }
        let Some(parsed) = midi::parse_pin(pin) else { continue };
        // ⚠ Transport state and clock tempo are STATE, not gestures. While a
        // DAW plays, `playing` is held and `bpm` changes every tick, so either
        // would keep the pressed set non-empty for as long as the transport
        // runs — and a capture only latches when that set empties. That left
        // Learn armed for ever, and an armed capture holds ALL of gamepad nav
        // inert (the flag is saved with the patch, so the widget stayed
        // un-enterable afterwards too). They are reachable from the pick row,
        // which is where a mapping on them belongs.
        if matches!(parsed, midi::MidiPin::Playing | midi::MidiPin::Bpm) {
            continue;
        }
        // Two pins ride along with every message and are not messages of their
        // own. The backend publishes each channel message twice — on its channel
        // and on the any-channel twin (`midi:note:*:60`) that any-channel
        // mappings match — so learning both made every note a two-pin chord.
        // And a note's velocity pin is part of the note. Learn captures the
        // message as it was sent; "any channel" is a choice made on the chip.
        // Likewise its aftertouch: that is the note's live value, not a
        // message of its own.
        if parsed.channel() == Some(midi::Channel::Any)
            || matches!(parsed, midi::MidiPin::Velocity { .. } | midi::MidiPin::PolyAftertouch { .. })
        {
            continue;
        }
        if parsed.is_continuous() {
            let v = sig.as_float();
            let changed_at = match seen.get(pin) {
                Some((prev, at)) if (v - prev).abs() < MIDI_MOVE_DELTA => *at,
                _ => now,
            };
            seen.insert(pin.clone(), (v, changed_at));
            if now - changed_at <= MIDI_MOVE_HOLD {
                out.push(pin.clone());
            }
        } else if sig.as_bool() {
            out.push(pin.clone());
        }
    }
    // A channel's pressure, pressed while a key on that channel is down, is that
    // key's pressure — part of the note (its live value when the keyboard sends
    // no poly aftertouch), not a second message in the chord.
    let note_channels: Vec<midi::Channel> = out.iter()
        .filter_map(|p| midi::parse_pin(p))
        .filter(|p| p.note_companions().is_some())
        .filter_map(|p| p.channel())
        .collect();
    out.retain(|p| match midi::parse_pin(p) {
        Some(midi::MidiPin::ChannelPressure { ch }) => !note_channels.contains(&ch),
        _ => true,
    });
    // A pin that stopped being published (back to rest) is forgotten, so the
    // next time it moves it reads as a fresh change rather than a stale one.
    seen.retain(|pin, _| live_signals.contains_key(&(dev_id.to_string(), pin.clone())));
    ui.ctx().data_mut(|d| d.insert_temp(key, seen));
    out
}

/// Read live OS keyboard state as canonical AutoMap pin IDs. Used on a mapping
/// card's output stage (Remapper `learning`, Lean, Touch Zones' gamepad learn)
/// so the user can map to keys that are otherwise only present on the bus when
/// a virtual KB/M sink is wired.
///
/// The PHYSICAL keyboard, read through Raw Input, whatever has focus — egui
/// only hears keys while a FlexInput window is focused, which the config
/// overlay over a game never is. It also leaves out the keys our own virtual
/// keyboard is sending. egui's view is the fallback when Raw Input is
/// unavailable.
pub(crate) fn remapper_kbm_pressed_now(
    ui: &egui::Ui,
    panic_shortcut: &crate::app::PanicShortcut,
) -> Vec<String> {
    let mut out: Vec<String> = match flexinput_virtual::physical_keys_held() {
        Some(keys) => keys.into_iter().map(String::from).collect(),
        None => egui_keys_pressed_now(ui),
    };
    // Typing into a value box (a gap's ms in the picker, say) isn't a key to
    // learn — nor is the Enter that ends it, still down the frame after: the
    // keyboard stays muted until every key typed while it had focus is up.
    let mute_id = egui::Id::new("remapper_kbm_learn_muted");
    let typing = ui.ctx().wants_keyboard_input();
    let muted = typing || ui.ctx().data(|d| d.get_temp::<bool>(mute_id)).unwrap_or(false);
    let still_muted = typing || (muted && !out.is_empty());
    ui.ctx().data_mut(|d| d.insert_temp(mute_id, still_muted));
    if muted {
        return Vec::new();
    }

    // Mouse buttons and scroll are intentionally NOT captured here.
    // They cannot be live-learned because the user must click Add (LMB) to
    // confirm a mapping — that very click would otherwise latch as part of
    // the captured combo. They are added via the Choose picker instead.

    // Block the panic-mode chord from being captured. If the currently
    // held set matches the configured Panic shortcut, drop it so the user
    // cannot accidentally rebind the emergency-stop onto a Remapper output.
    // We check exact equality (same modifiers + same key) so adjacent
    // chords still work — only the exact panic combo is filtered. Modifiers
    // match whichever side was pressed (the physical read names them sided).
    if let Some(ref panic_key_name) = panic_shortcut.key {
        let panic_id = if matches!(panic_key_name.as_str(), "Escape") {
            "key_escape".to_string()
        } else {
            format!("key_{}", panic_key_name.to_ascii_lowercase())
        };
        let held = |m: &str| {
            let sides = [format!("key_{m}"), format!("key_l{m}"), format!("key_r{m}")];
            out.iter().any(|p| sides.contains(p))
        };
        let modifiers_match = held("shift") == panic_shortcut.shift
            && held("ctrl") == panic_shortcut.ctrl
            && held("alt") == panic_shortcut.alt
            && held("win") == panic_shortcut.win;
        if modifiers_match && out.iter().any(|p| p == &panic_id) {
            out.retain(|p| {
                p != &panic_id
                    && !["shift", "ctrl", "alt", "win"].iter().any(|m| {
                        *p == format!("key_{m}") || *p == format!("key_l{m}") || *p == format!("key_r{m}")
                    })
            });
        }
    }
    out
}

/// egui's view of the held keys — only while a FlexInput window has focus, and
/// modifiers unsided. The fallback for [`remapper_kbm_pressed_now`].
fn egui_keys_pressed_now(ui: &egui::Ui) -> Vec<String> {
    let mut out = Vec::new();
    ui.input(|i| {
        let m = i.modifiers;
        if m.shift { out.push("key_shift".to_string()); }
        if m.ctrl  { out.push("key_ctrl".to_string()); }
        if m.alt   { out.push("key_alt".to_string()); }
        // egui maps Cmd (Mac) and Win/Super into `command` — surface as key_win
        // on Windows, key_ctrl is already covered above.
        if m.command && !m.ctrl { out.push("key_win".to_string()); }

        // Every other egui key. Shift/Ctrl/Alt/Cmd are not in Key::ALL — they
        // are reported through i.modifiers above, so no risk of double-adding.
        for &key in egui::Key::ALL {
            if i.key_down(key) {
                let id = remapper_key_to_pin_id(key);
                if !out.iter().any(|p| p == &id) {
                    out.push(id);
                }
            }
        }
    });
    out
}

/// Render a chip for one canonical pin: SVG icon if mapped under `skin`,
/// otherwise the textual display name. Chip height is fixed at 22 logical px
/// to align with surrounding text. The SVG is rasterized + cached in egui
/// memory keyed on (pin_id, skin, size, tint). Returns where it landed.
pub(crate) fn remapper_render_chip(ui: &mut egui::Ui, pin_id: &str, skin: crate::canvas::remapper_icons::Skin)
    -> egui::Rect
{
    use crate::canvas::remapper_icons;
    const CHIP_H: f32 = REMAPPER_CHIP_H;
    // Macro-port pins (and macro-style Virtual-Menu targets): resolve name +
    // icon through the per-frame registry (published by app.rs). Icon chip with
    // the name as tooltip, or a plain name label when the port has no icon. A
    // dangling id (port deleted while the mapping still references it) renders
    // a struck placeholder.
    if flexinput_core::macros::parse_macro_pin(pin_id).is_some()
        || flexinput_core::menu::parse_target_pin(pin_id).is_some()
        || flexinput_core::layers::parse_layer_pin(pin_id).is_some()
    {
        match crate::macro_icons::registry_entry(pin_id) {
            Some(entry) => {
                let hover = format!("{} ({})", entry.name, entry.signal_type.display_name());
                if let Some(tex) = crate::macro_icons::macro_port_icon_texture(
                    ui.ctx(), &entry.icon, &entry.icon_svg, CHIP_H)
                {
                    let rect = ui.add(egui::Image::new(&tex)
                        .fit_to_exact_size(egui::vec2(CHIP_H, CHIP_H))
                        .tint(Color32::WHITE))
                        .on_hover_text(hover).rect;
                    crate::macro_icons::paint_menu_target_badge(ui.painter(), rect, pin_id, Color32::WHITE);
                    return rect;
                } else {
                    return ui.label(egui::RichText::new(&entry.name).size(crate::settings::ui_size(13.0)).strong())
                        .on_hover_text(hover).rect;
                }
            }
            None => {
                return ui.label(egui::RichText::new("target?").size(crate::settings::ui_size(13.0)).weak().strikethrough())
                    .on_hover_text("This macro port / menu no longer exists").rect;
            }
        }
    }
    if let Some(p) = flexinput_core::midi::parse_pin(pin_id) {
        return ui.label(egui::RichText::new(p.short_label()).size(crate::settings::ui_size(13.0)).strong())
            .on_hover_text(p.display_name()).rect;
    }
    if let Some(p) = flexinput_core::flick::FlickPin::parse(pin_id) {
        return ui.label(egui::RichText::new(p.short_label()).size(crate::settings::ui_size(13.0)).strong())
            .on_hover_text(p.display_name()).rect;
    }
    if flexinput_core::raw_pad::is_extra_pin(pin_id) {
        let name = crate::raw_learn::extra_label(pin_id);
        return ui.label(egui::RichText::new(&name).size(crate::settings::ui_size(13.0)).strong())
            .on_hover_text(format!("{name} — this controller's own port")).rect;
    }
    if let Some(k) = flexinput_core::media::media_key(pin_id) {
        return ui.label(egui::RichText::new(media_chip_label(k)).size(crate::settings::ui_size(13.0)).strong())
            .on_hover_text(k.name).rect;
    }
    if pin_id == crate::kbm_picker::OPTICAL_CONTACT {
        return ui.label(egui::RichText::new("Sensor").size(crate::settings::ui_size(13.0)).strong())
            .on_hover_text(remapper_pin_display(pin_id)).rect;
    }
    let imu = flexinput_core::imu::imu_pin(pin_id);
    if let (Some(p), None) = (imu, remapper_icons::pin_svg(skin, pin_id)) {
        return ui.label(egui::RichText::new(imu_chip_label(p)).size(crate::settings::ui_size(13.0)).strong())
            .on_hover_text(p.name).rect;
    }
    if let Some(bytes) = remapper_icons::pin_svg(skin, pin_id) {
        let size_px = (CHIP_H * crate::widgets::raster_ppp(ui.ctx(), ui.layer_id())).round() as u32;
        // A glyph that stands for more than one control (the generic paddle,
        // a Steam Controller's trackpads) has its label cut out of it.
        let label = remapper_icons::extra_button_label(skin, pin_id);
        if let Some(tex) = glyph_texture(ui.ctx(), bytes, label, size_px) {
            let mut resp = ui.add(egui::Image::new(&tex)
                .fit_to_exact_size(egui::vec2(CHIP_H, CHIP_H))
                .tint(Color32::WHITE));
            // A motion glyph is clearer with its name to hand.
            if let Some(p) = imu {
                resp = resp.on_hover_text(p.name);
            }
            // A swipe of one of a two-pad controller's pads wears which pad it
            // was, and says it in full on hover: the glyph alone is the same
            // arrow either way.
            if flexinput_core::touchzones::swipe_field(pin_id).is_some() {
                resp = resp.on_hover_text(remapper_pin_display(pin_id));
            }
            remapper_icons::paint_pad_side_badge(ui.painter(), resp.rect, skin, pin_id, Color32::WHITE);
            return resp.rect;
        }
    }
    ui.label(egui::RichText::new(remapper_pin_display(pin_id)).size(crate::settings::ui_size(13.0)).strong()).rect
}

/// The height of a chip in a body's chord row.
pub(crate) const REMAPPER_CHIP_H: f32 = 28.0;

/// The colour time is drawn in, wherever a chord shows its timing.
pub(crate) const GAP_TINT: Color32 = Color32::from_rgb(0xE8, 0xB4, 0x41);

/// A gap's ms, as written under its stopwatch.
fn gap_text(ms: f32) -> String {
    format!("{ms:.0}ms")
}

/// How wide a gap marker for `ms` is in a `chip_h` row.
pub(crate) fn gap_marker_width(ctx: &egui::Context, chip_h: f32, ms: f32) -> f32 {
    let text_w = ctx.fonts_mut(|f| f.layout_no_wrap(
        gap_text(ms), crate::settings::ui_font(chip_h * 0.32), GAP_TINT).size().x);
    text_w.max(chip_h * 0.66)
}

/// Paint a gap in a chord: a stopwatch, with its time under it, in a
/// `chip_h`-tall slot at `top_left`. Returns its width.
pub(crate) fn paint_gap_marker(
    painter: &egui::Painter,
    ctx: &egui::Context,
    top_left: egui::Pos2,
    chip_h: f32,
    ms: f32,
) -> f32 {
    let w = gap_marker_width(ctx, chip_h, ms);
    let icon = chip_h * 0.62;
    // Rasterized for the canvas's zoom too (`raster_scale`); drawn at `icon` points.
    let raster = crate::widgets::raster_scale(ctx, painter.layer_id());
    if let Some(tex) = crate::macro_icons::macro_icon_texture(ctx, "stopwatch", icon * raster) {
        let rect = egui::Rect::from_min_size(top_left + egui::vec2((w - icon) * 0.5, 0.0), egui::vec2(icon, icon));
        painter.image(tex.id(), rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), GAP_TINT);
    }
    painter.text(
        top_left + egui::vec2(w * 0.5, chip_h),
        egui::Align2::CENTER_BOTTOM,
        gap_text(ms),
        crate::settings::ui_font(chip_h * 0.32),
        GAP_TINT,
    );
    w
}

/// Paint a pick's own duration as a badge in its chip's bottom-right corner.
pub(crate) fn paint_dur_badge(painter: &egui::Painter, chip: egui::Rect, ms: f32) {
    let galley = painter.layout_no_wrap(
        format!("{ms:.0}"), crate::settings::ui_font(chip.height() * 0.3), Color32::WHITE);
    let at = chip.max - galley.size();
    painter.rect_filled(egui::Rect::from_min_size(at, galley.size()).expand(1.0), 2.0,
        Color32::from_black_alpha(200));
    painter.galley(at, galley, Color32::WHITE);
}

/// A gap in a body's chord row.
pub(crate) fn remapper_render_gap(ui: &mut egui::Ui, ms: f32) -> egui::Response {
    let w = gap_marker_width(ui.ctx(), REMAPPER_CHIP_H, ms);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, REMAPPER_CHIP_H), egui::Sense::hover());
    paint_gap_marker(ui.painter(), ui.ctx(), rect.min, REMAPPER_CHIP_H, ms);
    resp.on_hover_text(format!("Waits {ms:.0} ms after the pick before it starts"))
}

/// A body's draft output row with its timing: picks, gaps as stopwatches,
/// own durations as badges. Without timing, just the chord.
pub(crate) fn remapper_render_timed_chord(
    ui: &mut egui::Ui,
    chord: &crate::kbm_picker::TimedChord,
    skin: crate::canvas::remapper_icons::Skin,
) {
    use crate::kbm_picker::ChordElem;
    if !chord.is_timed() {
        crate::canvas::viewer::remapper_render_chord(ui, &chord.pins, skin);
        return;
    }
    let elems = chord.elems(true);
    for (k, e) in elems.iter().enumerate() {
        match *e {
            ChordElem::Gap(i) => {
                remapper_render_gap(ui, chord.gaps.get(i).copied().unwrap_or(0.0));
            }
            ChordElem::Item(i) => {
                if k > 0 && matches!(elems[k - 1], ChordElem::Item(_)) {
                    ui.label(egui::RichText::new("+").size(crate::settings::ui_size(14.0)).strong().color(Color32::WHITE));
                }
                let rect = remapper_render_chip(ui, &chord.pins[i], skin);
                if let Some(ms) = chord.durs.get(i).copied().flatten() {
                    paint_dur_badge(ui.painter(), rect, ms);
                }
            }
        }
    }
}

/// A draft's chord with the timing kept beside it on `node`.
pub(crate) fn draft_timed_chord(node: Option<&NodeData>, draft_key: &str, pins: &[String])
    -> crate::kbm_picker::TimedChord
{
    let (gk, dk) = crate::kbm_picker::timing_keys(draft_key);
    crate::kbm_picker::TimedChord::from_params(
        pins.to_vec(),
        node.and_then(|n| n.params.get(&gk)),
        node.and_then(|n| n.params.get(&dk)),
    )
}

/// Paint a chord chip directly via the painter at `top_left`, sized
/// `chip_h × chip_h`. Resolution order for the icon:
///   1. SVG for the *current* skin → render at full tint.
///   2. SVG for any *other* skin → render at gray tint (the mapping was
///      created on a different device; we still show the icon so the user
///      sees which input it represents, but mark it visually inert).
///   3. No SVG anywhere → fall back to a left-aligned text pill, gray.
///
/// Returns the painted chip width (= `chip_h` for icons, larger for text).
pub(crate) fn paint_chord_chip_to_rect(
    painter: &egui::Painter,
    ctx: &egui::Context,
    top_left: egui::Pos2,
    chip_h: f32,
    pin_id: &str,
    skin: crate::canvas::remapper_icons::Skin,
) -> f32 {
    paint_chord_chip_tinted(painter, ctx, top_left, chip_h, pin_id, skin, Color32::WHITE)
}

/// [`paint_chord_chip_to_rect`] with its icon multiplied by `tint` (e.g. an
/// Area Mapper layer's colour); text pills stay as they are.
pub(crate) fn paint_chord_chip_tinted(
    painter: &egui::Painter,
    ctx: &egui::Context,
    top_left: egui::Pos2,
    chip_h: f32,
    pin_id: &str,
    skin: crate::canvas::remapper_icons::Skin,
    tint: Color32,
) -> f32 {
    use crate::canvas::remapper_icons::{self, Skin};

    // Macro-port pins (and macro-style Virtual-Menu targets): registry icon,
    // else a pill with the port's NAME (the raw "macro:{id}" / "menu:{id}_show"
    // token means nothing to the user). Dangling ids (port/menu deleted,
    // mapping kept) paint a dimmed placeholder pill.
    if flexinput_core::macros::parse_macro_pin(pin_id).is_some()
        || flexinput_core::menu::parse_target_pin(pin_id).is_some()
        || flexinput_core::layers::parse_layer_pin(pin_id).is_some()
    {
        match crate::macro_icons::registry_entry(pin_id) {
            Some(entry) => {
                if let Some(tex) = crate::macro_icons::macro_port_icon_texture(
                    ctx, &entry.icon, &entry.icon_svg, chip_h)
                {
                    let rect = egui::Rect::from_min_size(top_left, egui::vec2(chip_h, chip_h));
                    painter.image(tex.id(), rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        tint);
                    crate::macro_icons::paint_menu_target_badge(painter, rect, pin_id, tint);
                    return chip_h;
                }
                return paint_text_pill(painter, top_left, chip_h, entry.name, false);
            }
            None => return paint_text_pill(painter, top_left, chip_h, "target?".to_string(), true),
        }
    }

    // MIDI: no glyph exists, and the short name IS the rendering (bright, not
    // the dimmed "icon missing" pill).
    if let Some(p) = flexinput_core::midi::parse_pin(pin_id) {
        return paint_text_pill(painter, top_left, chip_h, p.short_label(), false);
    }
    // A bound flick says what it turns.
    if let Some(p) = flexinput_core::flick::FlickPin::parse(pin_id) {
        return paint_text_pill(painter, top_left, chip_h, p.short_label(), false);
    }
    // Media keys have no glyphs yet: the label is the rendering.
    if let Some(k) = flexinput_core::media::media_key(pin_id) {
        return paint_text_pill(painter, top_left, chip_h, media_chip_label(k), false);
    }
    // The Joy-Con 2 sensor has no glyph: the label is the rendering.
    if pin_id == crate::kbm_picker::OPTICAL_CONTACT {
        return paint_text_pill(painter, top_left, chip_h, "Sensor".to_string(), false);
    }
    // The pad's motion without a glyph: the label is the rendering.
    if let Some(p) = flexinput_core::imu::imu_pin(pin_id) {
        if remapper_icons::pin_svg(skin, pin_id).is_none() {
            return paint_text_pill(painter, top_left, chip_h, imu_chip_label(p), false);
        }
    }

    // Probe current skin first; fall back to any other skin that has the
    // icon. `tinted` is true when we matched a non-current skin — the chip
    // is then dimmed to communicate that it isn't available on the device.
    let mut found: Option<(&'static [u8], bool, Skin)> = None;
    if let Some(b) = remapper_icons::pin_svg(skin, pin_id) {
        found = Some((b, false, skin));
    } else {
        for s in [Skin::Xbox, Skin::Playstation, Skin::SwitchPro, Skin::Kbm] {
            if s == skin { continue; }
            if let Some(b) = remapper_icons::pin_svg(s, pin_id) {
                found = Some((b, true, s));
                break;
            }
        }
    }

    if let Some((bytes, dim, from)) = found {
        let size_px = (chip_h * crate::widgets::raster_ppp(ctx, painter.layer_id())).round() as u32;
        // A glyph that stands for more than one control has its label cut out.
        let label = remapper_icons::extra_button_label(from, pin_id);
        if let Some(tex) = glyph_texture(&ctx, bytes, label, size_px) {
            let rect = egui::Rect::from_min_size(top_left, egui::vec2(chip_h, chip_h));
            let tint = if dim { Color32::from_rgba_unmultiplied(255, 255, 255, 95) * tint }
                       else  { tint };
            painter.image(tex.id(), rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                tint);
            remapper_icons::paint_pad_side_badge(painter, rect, from, pin_id, tint);
            return chip_h;
        }
    }

    // Last-resort text pill — still useful for non-canonical pins (e.g.
    // unmapped keys). Dimmed so it reads as "label, no icon available".
    paint_text_pill(painter, top_left, chip_h, remapper_pin_display(pin_id), true)
}

/// Paint a rounded text pill at `top_left` and return its width. `dim` uses
/// the muted "label, no icon available" text; bright text is for labels that
/// ARE the intended rendering (e.g. a macro port's name).
pub(crate) fn paint_text_pill(
    painter: &egui::Painter,
    top_left: egui::Pos2,
    chip_h: f32,
    label: String,
    dim: bool,
) -> f32 {
    paint_text_pill_fit(painter, top_left, chip_h, label, dim, f32::INFINITY)
}

/// [`paint_text_pill`] cut to `max_w` when its label wants more: the middle
/// goes to "…" so both ends — a sub-patch layer's own name most of all — stay
/// on the card. See [`chip_full_label`] for what the chip's tooltip says.
pub(crate) fn paint_text_pill_fit(
    painter: &egui::Painter,
    top_left: egui::Pos2,
    chip_h: f32,
    label: String,
    dim: bool,
    max_w: f32,
) -> f32 {
    let font = crate::settings::ui_font(chip_h * 0.48);
    let text_col = if dim {
        Color32::from_rgba_unmultiplied(255, 255, 255, 160)
    } else {
        Color32::WHITE
    };
    let pad_x = chip_h * 0.30;
    let label = fit_label(painter, &label, font.clone(), (max_w - pad_x * 2.0).max(0.0));
    let galley = painter.layout_no_wrap(label, font, text_col);
    let pill_w = (galley.size().x + pad_x * 2.0).min(max_w);
    let rect = egui::Rect::from_min_size(top_left, egui::vec2(pill_w, chip_h));
    painter.rect_filled(rect, chip_h * 0.18, Color32::from_rgba_unmultiplied(0x76, 0x76, 0x76, 140));
    painter.galley(
        egui::pos2(rect.left() + pad_x, rect.center().y - galley.size().y * 0.5),
        galley,
        text_col,
    );
    pill_w
}

/// How a chip paints: an icon at `chip_h` square, or a text pill whose label IS
/// the rendering. THE one answer for both the painter and the measurer
/// ([`chip_natural_width`]), so a chip's width can never disagree with what the
/// chip paints.
enum ChipPlan {
    /// The port's own icon, or a gamepad glyph: `chip_h` square.
    Icon,
    /// A text pill whose label is the intended rendering, bright.
    Text(String),
    /// A text pill standing in for an icon that doesn't exist, dimmed.
    DimText(String),
}

/// What `pin_id` paints as, in `skin`'s glyphs — the same order
/// [`paint_chord_chip_tinted`] resolves an icon in.
fn chip_plan(pin_id: &str, skin: crate::canvas::remapper_icons::Skin) -> ChipPlan {
    use crate::canvas::remapper_icons::{self, Skin};

    // Macro-port pins (and macro-style Virtual-Menu targets) and layer pins:
    // the registry's icon when the port/layer has one, its NAME when not — a
    // sub-patch layer reads "General purpose with Two-way LS curve v2 › Layer 1
    // — Toggle"; a bare "macro:1f3a9c2b" token means nothing. A deleted port's
    // dangling id is a dimmed placeholder.
    if flexinput_core::macros::parse_macro_pin(pin_id).is_some()
        || flexinput_core::menu::parse_target_pin(pin_id).is_some()
        || flexinput_core::layers::parse_layer_pin(pin_id).is_some()
    {
        return match crate::macro_icons::registry_entry(pin_id) {
            Some(e) if !e.icon_svg.is_empty() || crate::macro_icons::is_icon_key(&e.icon) => ChipPlan::Icon,
            Some(e) => ChipPlan::Text(e.name),
            None => ChipPlan::DimText("target?".to_string()),
        };
    }
    // MIDI: no glyph exists, and the short name IS the rendering.
    if let Some(p) = flexinput_core::midi::parse_pin(pin_id) {
        return ChipPlan::Text(p.short_label());
    }
    // A bound flick says what it turns.
    if let Some(p) = flexinput_core::flick::FlickPin::parse(pin_id) {
        return ChipPlan::Text(p.short_label());
    }
    // Media keys have no glyphs yet: the label is the rendering.
    if let Some(k) = flexinput_core::media::media_key(pin_id) {
        return ChipPlan::Text(media_chip_label(k));
    }
    // The Joy-Con 2 sensor has no glyph: the label is the rendering.
    if pin_id == crate::kbm_picker::OPTICAL_CONTACT {
        return ChipPlan::Text("Sensor".to_string());
    }
    // The pad's motion: a glyph where the skin has one, its name where not.
    if let Some(p) = flexinput_core::imu::imu_pin(pin_id) {
        return match remapper_icons::pin_svg(skin, pin_id) {
            None => ChipPlan::Text(imu_chip_label(p)),
            Some(_) => ChipPlan::Icon,
        };
    }
    // A pad glyph on this skin, or on any other (a mapping made on a different
    // device, shown dimmed); anything else is a label, dimmed.
    if remapper_icons::pin_svg(skin, pin_id).is_some() {
        return ChipPlan::Icon;
    }
    for s in [Skin::Xbox, Skin::Playstation, Skin::SwitchPro, Skin::Kbm] {
        if s == skin { continue; }
        if remapper_icons::pin_svg(s, pin_id).is_some() { return ChipPlan::Icon; }
    }
    ChipPlan::DimText(remapper_pin_display(pin_id))
}

/// The width `pin_id`'s chip wants at `chip_h`: the icon's square, or the whole
/// label plus the pill's padding.
pub(crate) fn chip_natural_width(
    painter: &egui::Painter,
    pin_id: &str,
    chip_h: f32,
    skin: crate::canvas::remapper_icons::Skin,
) -> f32 {
    match chip_plan(pin_id, skin) {
        ChipPlan::Icon => chip_h,
        ChipPlan::Text(l) | ChipPlan::DimText(l) => {
            let font = crate::settings::ui_font(chip_h * 0.48);
            painter.layout_no_wrap(l, font, Color32::WHITE).size().x + chip_h * 0.60
        }
    }
}

/// The whole name a text chip stands for — what a chip cut to fit its row shows
/// on hover. `None` for a chip that paints an icon: its picture is the name.
pub(crate) fn chip_full_label(
    pin_id: &str,
    skin: crate::canvas::remapper_icons::Skin,
) -> Option<String> {
    match chip_plan(pin_id, skin) {
        ChipPlan::Icon => None,
        ChipPlan::Text(l) | ChipPlan::DimText(l) => Some(l),
    }
}

/// [`paint_chord_chip_tinted`] with the width the chip is allowed: its row's
/// remaining space. An icon is `chip_h` square and never cut; a text pill
/// longer than `max_w` is cut with [`fit_label`] so it stays inside the card,
/// and its full name ([`chip_full_label`]) goes in the chip's tooltip.
pub(crate) fn paint_chord_chip_fit(
    painter: &egui::Painter,
    ctx: &egui::Context,
    top_left: egui::Pos2,
    chip_h: f32,
    pin_id: &str,
    skin: crate::canvas::remapper_icons::Skin,
    tint: Color32,
    max_w: f32,
) -> f32 {
    match chip_plan(pin_id, skin) {
        ChipPlan::Icon => paint_chord_chip_tinted(painter, ctx, top_left, chip_h, pin_id, skin, tint),
        ChipPlan::Text(l) => paint_text_pill_fit(painter, top_left, chip_h, l, false, max_w),
        ChipPlan::DimText(l) => paint_text_pill_fit(painter, top_left, chip_h, l, true, max_w),
    }
}

/// Cut `label` to `max_text_w`, keeping BOTH ends: the middle goes to "…". A
/// sub-patch layer's chip reads "General purpose with Two-way LS curve v2 ›
/// Layer 1 — Toggle", and the layer at the end is the part that says what the
/// card does, so a tail cut would leave a pill of noise.
fn fit_label(painter: &egui::Painter, label: &str, font: egui::FontId, max_text_w: f32) -> String {
    let fits = |s: &str| painter
        .layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE)
        .size()
        .x
        <= max_text_w;
    if max_text_w <= 0.0 || fits(label) {
        return label.to_string();
    }
    let chars: Vec<char> = label.chars().collect();
    // Fewer kept letters each pass, weighted toward the tail.
    for keep in (1..chars.len()).rev() {
        let head = keep / 3;
        let cut: String = chars[..head]
            .iter()
            .chain(std::iter::once(&'…'))
            .chain(chars[chars.len() - (keep - head)..].iter())
            .collect();
        if fits(&cut) {
            return cut;
        }
    }
    "…".to_string()
}

/// Render the long-arrow SVG glyph between a mapping's input chips and its
/// output chips. Rasterized once via the existing SVG path and cached in egui
/// memory keyed on target size. Alpha-0 tint preserves the SVG's own color.
pub(crate) fn remapper_render_arrow(ui: &mut egui::Ui) {
    use crate::canvas::remapper_icons;
    const H: f32 = 22.0;
    let size_px = (H * crate::widgets::raster_ppp(ui.ctx(), ui.layer_id())).round() as u32;
    let cache_key = egui::Id::new(("remapper_arrow_svg", size_px));
    let tex = crate::widgets::tex_cache::get(ui.ctx(), cache_key)
        .or_else(|| {
            let text = std::str::from_utf8(remapper_icons::ARROW_LONG_SVG).ok()?;
            let img = rasterize_svg_recolored(text, size_px, size_px, "override", Color32::TRANSPARENT)?;
            let handle = ui.ctx().load_texture(
                "remapper_arrow_long",
                img,
                egui::TextureOptions::LINEAR,
            );
            crate::widgets::tex_cache::put(ui.ctx(), cache_key, handle.clone());
            Some(handle)
        });
    if let Some(tex) = tex {
        ui.add(egui::Image::new(&tex)
            .fit_to_exact_size(egui::vec2(H, H))
            .tint(Color32::WHITE));
    } else {
        ui.label(egui::RichText::new("→").size(crate::settings::ui_size(14.0)).weak());
    }
}

/// Detect the upstream device family for a Remapper's AutoMap input, falling
/// back to Xbox when no device is wired or auto detection fails. The user's
/// manual override in `node.params["skin"]` takes precedence.
pub(crate) fn remapper_resolve_skin(
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    override_param: &str,
    automap_parent: Option<&AutomapGlowParent<'_>>,
) -> crate::canvas::remapper_icons::Skin {
    use crate::canvas::remapper_icons::Skin;
    let chosen = Skin::from_str(override_param);
    if chosen != Skin::Auto { return chosen; }
    let dev = remapper_upstream_device_id(snarl, node_id, 0, automap_parent);
    match dev {
        Some(d) => crate::canvas::remapper_icons::skin_from_device_id(&d),
        None => Skin::Xbox,
    }
}

/// The glyph dialect for a mapping node's OUTPUTS: that of the device its
/// AutoMap output ends at (a virtual DualSense sends ✕, not A), Xbox when it
/// ends nowhere yet.
pub(crate) fn remapper_out_skin(
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    automap_parent: Option<&AutomapGlowParent<'_>>,
) -> crate::canvas::remapper_icons::Skin {
    crate::app::find_automap_dest_sink_for_viewer(snarl, node_id, automap_parent)
        .map(|d| crate::canvas::remapper_icons::skin_from_device_id(&d))
        .unwrap_or(crate::canvas::remapper_icons::Skin::Xbox)
}

fn picker_skins_id(path: &[usize], node_id: NodeId) -> egui::Id {
    egui::Id::new(("fxi_picker_skins", path.to_vec(), node_id.0))
}

/// Publish a mapping node's input and output glyph dialects for the Choose
/// picker, which draws the pad in the dialect of the side it's choosing. Every
/// frame the body draws, keyed like a picker session (sub-patch path + node).
pub(crate) fn publish_picker_skins(
    ctx: &egui::Context,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    node_id: NodeId,
    skins: (crate::canvas::remapper_icons::Skin, crate::canvas::remapper_icons::Skin),
) {
    let id = picker_skins_id(&subpatch_path(automap_parent), node_id);
    ctx.data_mut(|d| d.insert_temp(id, skins));
}

/// A picker target's `(input, output)` glyph dialects, as its body published.
pub(crate) fn picker_skins(
    ctx: &egui::Context,
    path: &[usize],
    node_id: NodeId,
) -> Option<(crate::canvas::remapper_icons::Skin, crate::canvas::remapper_icons::Skin)> {
    ctx.data(|d| d.get_temp(picker_skins_id(path, node_id)))
}

/// Move an output draft's timing (gaps, own durations — see
/// `kbm_picker::TimedChord`) onto the card being added from it, as the card's
/// `out_gap` / `out_dur`, and clear it from the draft. A gap left waiting after
/// the last pick has nothing to wait for, and goes.
pub(crate) fn take_draft_timing(
    node: &mut NodeData,
    draft_key: &str,
    pins: &[String],
    card: &mut serde_json::Map<String, Value>,
) {
    let (gk, dk) = crate::kbm_picker::timing_keys(draft_key);
    let mut chord = crate::kbm_picker::TimedChord::from_params(
        pins.to_vec(), node.params.get(&gk), node.params.get(&dk));
    if let Some(waiting) = chord.gaps.last_mut() {
        *waiting = 0.0;
    }
    if chord.is_timed() {
        card.insert(flexinput_engine::eval::OUT_GAP_KEY.into(), chord.gaps_json());
        card.insert(flexinput_engine::eval::OUT_DUR_KEY.into(), chord.durs_json());
    }
    clear_draft_timing(node, draft_key);
}

/// Drop an output draft's timing — whenever the draft itself is emptied or
/// replaced, so a gap can't outlive the picks it sat between.
pub(crate) fn clear_draft_timing(node: &mut NodeData, draft_key: &str) {
    let (gk, dk) = crate::kbm_picker::timing_keys(draft_key);
    node.params.remove(&gk);
    node.params.remove(&dk);
}

/// Leave a card whose `in` / `out` were just changed in place (the Choose
/// picker editing an existing card) the way Add leaves a new one:
///   • an output gap with no pick after it — a "+ Gap" still waiting — goes,
///     and the timing arrays go too once nothing timed is left;
/// and, with `input_rules` (a Remapper's or Map Action's card, whose input is
/// a device's — not a lean's or a zone's, which are analog by nature):
///   • a touchpad swipe output drives in the Analog press mode (Add's rule);
///   • Analog stays only with an analog input to take a magnitude from, else
///     the card goes back to Normal (the patch-load migration's rule).
/// Run once when the edit ends, not on every pick: emptying an input to
/// re-pick it mustn't cost the card its Analog mode on the way. Idempotent.
pub(crate) fn tidy_edited_card(card: &mut serde_json::Map<String, Value>, input_rules: bool) {
    use flexinput_engine::eval::{OUT_DUR_KEY, OUT_GAP_KEY};
    let outs: Vec<String> = card.get("out").and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let mut chord = crate::kbm_picker::TimedChord::from_params(
        outs.clone(), card.get(OUT_GAP_KEY), card.get(OUT_DUR_KEY));
    if let Some(waiting) = chord.gaps.last_mut() {
        *waiting = 0.0;
    }
    if chord.is_timed() {
        card.insert(OUT_GAP_KEY.into(), chord.gaps_json());
        card.insert(OUT_DUR_KEY.into(), chord.durs_json());
    } else {
        card.remove(OUT_GAP_KEY);
        card.remove(OUT_DUR_KEY);
    }
    if !input_rules {
        return;
    }
    if outs.iter().any(|p| remapper_out_is_swipe(p)) {
        card.insert("mode".to_string(), Value::String("analog".to_string()));
    }
    let analog = card.get("mode").and_then(|v| v.as_str()) == Some("analog");
    if analog && !flexinput_engine::card_allows_analog_mode(&Value::Object(card.clone())) {
        card.remove("mode");
        card.remove("window_ms");
        card.remove("sustain");
    }
}

/// True for the synthetic touchpad-swipe output pins (continuous → analog mode).
pub(crate) fn remapper_out_is_swipe(pin_id: &str) -> bool {
    matches!(pin_id, "touch_swipe_x" | "touch_swipe_y")
}

/// Canonical pin id for an arbitrary egui Key. Modifiers and Escape get their
/// canonical short names so they round-trip with am_canon::ALL_PINS. Anything
/// else becomes `key_<lowercase debug>` (e.g. `key_a`, `key_space`, `key_f5`).
pub(crate) fn remapper_key_to_pin_id(key: egui::Key) -> String {
    match key {
        egui::Key::Escape => "key_escape".to_string(),
        // egui has no CapsLock variant; on Windows winit reports the Caps
        // Lock physical key as F18 through egui. Treat F18 as Caps Lock so
        // it captures correctly and uses the existing capslock SVG/enigo.
        egui::Key::F18 => "key_capslock".to_string(),
        // Egui exposes shifted-character variants for several keys; fold
        // them back to the physical key so they pick up the right icon
        // and map to the unshifted canonical pin.
        egui::Key::OpenCurlyBracket  => "key_openbracket".to_string(),
        egui::Key::CloseCurlyBracket => "key_closebracket".to_string(),
        egui::Key::Colon             => "key_semicolon".to_string(),
        egui::Key::Pipe              => "key_backslash".to_string(),
        egui::Key::Questionmark      => "key_slash".to_string(),
        egui::Key::Exclamationmark   => "key_1".to_string(),
        egui::Key::Plus              => "key_equals".to_string(),
        _ => format!("key_{}", format!("{:?}", key).to_lowercase()),
    }
}

/// A chip's text for a media key: "Media" and its short name, so "Play" and
/// "Stop" can't be taken for a key's.
pub(crate) fn media_chip_label(k: &flexinput_core::media::MediaKey) -> String {
    format!("Media {}", k.short)
}

/// A chip's text for an IMU input: its family, then its axis and direction
/// ("Gyro Y→", "Tilt N↑").
pub(crate) fn imu_chip_label(p: &flexinput_core::imu::ImuPin) -> String {
    format!("{} {}", p.kind.label(), p.short)
}

pub(crate) fn remapper_pin_display(pin_id: &str) -> String {
    if let Some(name) = crate::model::connected_pad_pin_names(pin_id) {
        return name.0.to_string();
    }
    if let Some(p) = am_canon::ALL_PINS.iter().find(|p| p.id == pin_id) {
        return p.display_name.to_string();
    }
    if let Some(p) = flexinput_core::imu::imu_pin(pin_id) {
        return p.name.to_string();
    }
    if pin_id == flexinput_core::imu::ORIENT_NEUTRAL_PIN {
        return flexinput_core::imu::ORIENT_NEUTRAL_NAME.to_string();
    }
    if pin_id == flexinput_core::imu::GYRO_CAL_PIN {
        return flexinput_core::imu::GYRO_CAL_NAME.to_string();
    }
    if pin_id == flexinput_core::imu::GYRO_SUPPRESS_PIN {
        return flexinput_core::imu::GYRO_SUPPRESS_NAME.to_string();
    }
    if pin_id == flexinput_core::imu::GYRO_SUPPRESS_TOGGLE_PIN {
        return flexinput_core::imu::GYRO_SUPPRESS_TOGGLE_NAME.to_string();
    }
    if let Some(k) = flexinput_core::media::media_key(pin_id) {
        return k.name.to_string();
    }
    if let Some(p) = flexinput_core::midi::parse_pin(pin_id) {
        return p.display_name();
    }
    if let Some(p) = flexinput_core::flick::FlickPin::parse(pin_id) {
        return p.display_name();
    }
    if flexinput_core::raw_pad::is_extra_pin(pin_id) {
        return crate::raw_learn::extra_label(pin_id);
    }
    // Synthetic stick-cardinal pins (derived inside Remapper, not canonical).
    match pin_id {
        "left_stick_up"     => return "L.Stick Up".into(),
        "left_stick_down"   => return "L.Stick Down".into(),
        "left_stick_left"   => return "L.Stick Left".into(),
        "left_stick_right"  => return "L.Stick Right".into(),
        "right_stick_up"    => return "R.Stick Up".into(),
        "right_stick_down"  => return "R.Stick Down".into(),
        "right_stick_left"  => return "R.Stick Left".into(),
        "right_stick_right" => return "R.Stick Right".into(),
        "touchpad_left"     => return "Touchpad Left (Click)".into(),
        "touchpad_center"   => return "Touchpad Center (Click)".into(),
        "touchpad_right"    => return "Touchpad Right (Click)".into(),
        "touchpad_any"      => return "Touchpad Click (Any)".into(),
        "touch_left"        => return "Touchpad Left (Touch)".into(),
        "touch_center"      => return "Touchpad Center (Touch)".into(),
        "touch_right"       => return "Touchpad Right (Touch)".into(),
        "touch_swipe_x"     => return "Touchpad Swipe ↔".into(),
        "touch_swipe_y"     => return "Touchpad Swipe ↕".into(),
        // A pad's own swipe gesture, per touch field: which way it went, or how
        // far along an axis. On a pad with two trackpads of its own the fields
        // are its pads, and it is named for them by `connected_pad_pin_names`,
        // above.
        _ if flexinput_core::touchzones::swipe_field(pin_id).is_some() => {
            use flexinput_core::touchzones as tz;
            let field = tz::swipe_field(pin_id).unwrap_or(0);
            let way = match tz::swipe_pin_of(pin_id) {
                Some((_, tz::SWIPE_UP)) => "↑",
                Some((_, tz::SWIPE_DOWN)) => "↓",
                Some((_, tz::SWIPE_LEFT)) => "←",
                Some((_, _)) => "→",
                None => match tz::swipe_axis_pin_of(pin_id) {
                    Some((_, 0)) => "↔",
                    _ => "↕",
                },
            };
            return format!("Touch {} Swipe {way}", field + 1);
        }
        // Virtual Menu card trigger tokens (the zone's selection / highlight).
        "menu_sel"          => return "Select".into(),
        "menu_hover"        => return "Hover".into(),
        // Area Mapper card trigger tokens.
        "area_in"           => return "In".into(),
        "area_enter"        => return "Enter".into(),
        "area_leave"        => return "Leave".into(),
        _ => {}
    }
    // Macro ports and Virtual-Menu targets: the raw "macro:{id}" /
    // "menu:{id}_show" token means nothing to the user — show the registry
    // name (the port's name / "Menu — Show"). Dangling ids fall through to
    // the raw token, which at least marks the mapping as broken.
    if flexinput_core::macros::parse_macro_pin(pin_id).is_some()
        || flexinput_core::menu::parse_target_pin(pin_id).is_some()
        || flexinput_core::layers::parse_layer_pin(pin_id).is_some()
    {
        if let Some(e) = crate::macro_icons::registry_entry(pin_id) {
            return e.name;
        }
    }
    // Fall back to a humanised form of the raw id. `key_space` → "Space",
    // `key_a` → "A", `key_f5` → "F5". Unknown prefix → return id as-is.
    if let Some(rest) = pin_id.strip_prefix("key_") {
        let mut chars = rest.chars();
        let first = chars.next().unwrap_or('?').to_ascii_uppercase();
        return format!("{}{}", first, chars.as_str());
    }
    pin_id.to_string()
}

/// Short, skin-aware label for a nav (face) button used in gamepad-flow status
/// hints. `which` is "north" / "east" / "south" / "west". Xbox uses letters, PS
/// the shapes, Switch the swapped A/B layout; anything else falls back to the
/// cardinal name in brackets. (Reserved for future status-hint use.)
#[allow(dead_code)]
pub(crate) fn nav_button_label(skin: crate::canvas::remapper_icons::Skin, which: &str) -> &'static str {
    use crate::canvas::remapper_icons::Skin;
    match (skin, which) {
        (Skin::Xbox, "north") => "Y",
        (Skin::Xbox, "east")  => "B",
        (Skin::Xbox, "south") => "A",
        (Skin::Xbox, "west")  => "X",
        (Skin::Playstation, "north") => "△",
        (Skin::Playstation, "east")  => "○",
        (Skin::Playstation, "south") => "✕",
        (Skin::Playstation, "west")  => "□",
        (_, "north") => "North",
        (_, "east")  => "East",
        (_, "south") => "South",
        (_, "west")  => "West",
        _ => "?",
    }
}

pub(crate) fn remapper_read_str_array(node: &NodeData, key: &str) -> Vec<String> {
    node.params.get(key)
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default()
}

pub(crate) fn remapper_write_str_array(node: &mut NodeData, key: &str, vals: &[String]) {
    let arr: Vec<Value> = vals.iter().map(|s| Value::String(s.clone())).collect();
    node.params.insert(key.to_string(), Value::Array(arr));
}

/// Press-mode glyphs shown on the per-mapping mode button. The popup menu
/// the button opens uses the same glyphs as visual cues.
pub(crate) fn remapper_press_mode_glyph(mode: &str) -> &'static str {
    match mode {
        "short"      => "↕",
        "long"       => "⇓",
        "double"     => "↡",
        "on_press"   => "↧",
        "on_release" => "↥",
        "sequence"   => "⇉",
        "analog"     => "∿",
        _            => "↓",
    }
}

pub(crate) fn remapper_press_mode_label(mode: &str) -> &'static str {
    match mode {
        "short"      => "Short press",
        "long"       => "Long press",
        "double"     => "Double tap",
        "on_press"   => "On press",
        "on_release" => "On release",
        "sequence"   => "Sequence",
        "analog"     => "Analog",
        _            => "Normal (gate)",
    }
}

#[cfg(test)]
mod learn_mute_tests {
    use super::*;

    /// With the toggle on, holding a grip and a stick cap leaves Learn waiting for
    /// the button that's actually pressed. Only the pins in the mark are skipped.
    #[test]
    fn learn_skips_only_the_pins_marked_capacitive() {
        let dev = "sdl:generic:a";
        let k = |pin: &str| (dev.to_string(), pin.to_string());
        let mut live = std::collections::HashMap::new();
        for pin in ["btn_misc3", "btn_misc5", "btn_misc1", "btn_south"] {
            live.insert(k(pin), Signal::Bool(true));
        }
        let mut seen = remapper_pressed_now(&live, dev);
        seen.sort();
        assert_eq!(seen, ["btn_misc1", "btn_misc3", "btn_misc5", "btn_south"], "unmarked, all count");

        let mask = am_canon::capacitive_misc_mask(0x28DE, 0x1304);
        live.insert(k(am_canon::CAPACITIVE_LEARN_MUTE_PIN), Signal::Float(mask as f32));
        let mut seen = remapper_pressed_now(&live, dev);
        seen.sort();
        assert_eq!(seen, ["btn_misc1", "btn_south"]);
        assert_eq!(live.get(&k("btn_misc5")).map(|s| s.as_bool()), Some(true), "the pin itself stays live");
    }

    /// The same mute over the names a Steam Controller read off its own reports
    /// uses: its stick caps and grips are skipped, its Capture (the three-dot
    /// button) is a button and counts.
    #[test]
    fn learn_skips_the_raw_pads_own_sensors_too() {
        let dev = "sdl:generic:triton";
        let k = |pin: &str| (dev.to_string(), pin.to_string());
        let mut live = std::collections::HashMap::new();
        for pin in ["btn_cap_l", "btn_grip_r", "btn_capture", "btn_south"] {
            live.insert(k(pin), Signal::Bool(true));
        }
        live.insert(k(am_canon::CAPACITIVE_LEARN_MUTE_PIN),
            Signal::Float(am_canon::STEAM_RAW_CAPACITIVE_MASK as f32));
        let mut seen = remapper_pressed_now(&live, dev);
        seen.sort();
        assert_eq!(seen, ["btn_capture", "btn_south"]);
    }
}

#[cfg(test)]
mod tidy_edited_card_tests {
    use super::*;
    use serde_json::json;

    fn tidy(card: Value) -> Value {
        let mut m = card.as_object().cloned().unwrap();
        tidy_edited_card(&mut m, true);
        Value::Object(m)
    }

    #[test]
    fn a_zone_or_lean_card_keeps_its_mode_whatever_its_trigger() {
        // A zone's trigger is no analog pin, yet its Analog mode is its own.
        let mut m = json!({ "in": ["tz_touch"], "out": ["right_stick_x"], "mode": "analog",
                            "out_gap": [0.0, 30.0] }).as_object().cloned().unwrap();
        tidy_edited_card(&mut m, false);
        assert_eq!(m["mode"], json!("analog"));
        // Its waiting gap still goes.
        assert!(m.get("out_gap").is_none());
    }

    #[test]
    fn a_gap_left_waiting_after_the_last_pick_goes() {
        // "Ctrl, 50 ms, C" then a "+ Gap" never followed by a pick.
        let card = tidy(json!({ "in": ["btn_south"], "out": ["key_lctrl", "key_c"],
                                "out_gap": [0.0, 50.0, 50.0] }));
        assert_eq!(card["out_gap"], json!([0.0, 50.0]));
        assert_eq!(card["out_dur"], json!([]));
    }

    #[test]
    fn timing_goes_once_nothing_timed_is_left() {
        let card = tidy(json!({ "in": ["btn_south"], "out": ["key_e"],
                                "out_gap": [0.0, 50.0], "out_dur": [] }));
        assert!(card.get("out_gap").is_none() && card.get("out_dur").is_none());
        // A plain card is left as it was.
        let plain = json!({ "in": ["btn_south"], "out": ["key_e"], "mode": "short", "window_ms": 150.0 });
        assert_eq!(tidy(plain.clone()), plain);
    }

    #[test]
    fn analog_needs_an_analog_input_and_a_swipe_needs_analog() {
        // The stick taken out of an Analog card: back to Normal.
        let card = tidy(json!({ "in": ["btn_south"], "out": ["key_w"],
                                "mode": "analog", "window_ms": 200.0, "sustain": true }));
        assert!(card.get("mode").is_none() && card.get("window_ms").is_none() && card.get("sustain").is_none());
        // A swipe output on an analog input drives in Analog, as Add sets it.
        let card = tidy(json!({ "in": ["right_stick_right"], "out": ["touch_swipe_x"] }));
        assert_eq!(card["mode"], json!("analog"));
        // Running it again changes nothing.
        assert_eq!(tidy(card.clone()), card);
    }
}
