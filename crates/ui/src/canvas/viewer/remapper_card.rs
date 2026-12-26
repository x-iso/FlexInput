//! Pixel-accurate mapping card renderer shared by Remapper / Map Action /
//! Touch Zones / Lean card lists.

use super::*;

/// Pixel-accurate mapping card outcome.
pub(crate) struct MappingCardResult {
    /// True if the delete (×) button was clicked.
    pub(crate) delete_clicked: bool,
    /// True if the mapping object was modified by any header control.
    pub(crate) changed: bool,
    /// Drag interaction on the card's reorder handle: the whole body (below
    /// the header strip), or — on a card whose rows open the picker
    /// ([`RowEdit`]) — the grip on its right edge. Used by the caller's
    /// reorder state machine. `None` when reordering is disabled for this card.
    pub(crate) drag_handle: Option<egui::Response>,
    /// The card's full on-screen rect (origin + size) at its natural (un-lifted)
    /// position, in the current UI's coordinate space.
    pub(crate) rect: egui::Rect,
    /// A MIDI chip was clicked: `(out row?, chip index)`. The card can't open the
    /// MIDI editor itself — it doesn't know which sub-patch its node sits in — so
    /// it hands the click to the body, which does.
    pub(crate) midi_chip_clicked: Option<(bool, usize)>,
    /// The in or out row was clicked ([`RowEdit`] cards only): the body opens
    /// the Choose picker on that side of this card.
    pub(crate) row_clicked: Option<crate::kbm_picker::PickStage>,
}

/// A card whose rows can be edited in place: a click on a row opens the Choose
/// picker on the side of the mapping it shows, so the body is no longer free to
/// grab, and the reorder drag moves to a grip on the card's right edge. Every
/// card list has one; a row whose side can't be picked (a zone's trigger) just
/// isn't a button.
#[derive(Clone, Copy, Default)]
pub(crate) struct RowEdit {
    /// The side a click on the first row asks the picker for: the card's input
    /// — or, on a Lean card, whose one row is its outputs, its output.
    pub(crate) in_row: Option<crate::kbm_picker::PickStage>,
    /// The side a click on the out row asks for.
    pub(crate) out_row: Option<crate::kbm_picker::PickStage>,
    /// The side an open picker is editing on this very card, ringed on its row.
    pub(crate) active: Option<crate::kbm_picker::PickStage>,
}

impl RowEdit {
    /// A Remapper card: input and output both.
    pub(crate) fn in_and_out(active: Option<crate::kbm_picker::PickStage>) -> Self {
        use crate::kbm_picker::PickStage;
        RowEdit { in_row: Some(PickStage::Input), out_row: Some(PickStage::Output), active }
    }

    /// A card with one row, showing side `stage`: a Map Action's input, or a
    /// Lean card's outputs.
    pub(crate) fn one_row(stage: crate::kbm_picker::PickStage, active: Option<crate::kbm_picker::PickStage>) -> Self {
        RowEdit { in_row: Some(stage), out_row: None, active }
    }

    /// A zone's card (Touch Zones, Virtual Menu, Area Mapper): the output only —
    /// its trigger is the zone.
    pub(crate) fn out_only(active: Option<crate::kbm_picker::PickStage>) -> Self {
        RowEdit { in_row: None, out_row: Some(crate::kbm_picker::PickStage::Output), active }
    }
}

/// Width of a [`RowEdit`] card's reorder grip, in design px.
const GRIP_DESIGN_W: f32 = 16.0;

/// Render a mapping card pixel-accurate to Figma node 358:2 (Frame 1 → Group 1).
///
/// Card dimensions: 358×102 (card_w × CARD_H below).
///   Header strip (y=0..31): controls all at y=5, h=20:
///     × (5,5,20×20) | mode (33,5,20×20) | time gap (61,5,137×20)
///                   | hold (206,5,62×20) | turbo (274,5,80×20)
///   Body strip (y=31..102, fill #3C3C3C):
///     in chip   (5,40,48×20)   chord chips start at (62,37), 26×26, pitch 32
///     out chip  (5,72,48×20)   chord chips start at (62,69)
///
/// All sizes are in Figma px and rendered 1:1. Drawn at the current cursor
/// position; the caller is responsible for sizing its container to fit.
pub(crate) fn remapper_mapping_card_pixel(
    ui: &mut egui::Ui,
    node_id: NodeId,
    mapping_idx: usize,
    mapping: &mut serde_json::Map<String, Value>,
    in_pins: &[String],
    out_pins: Option<&[String]>,    // None → Map Action variant (single row)
    skin: crate::canvas::remapper_icons::Skin,
    out_skin: crate::canvas::remapper_icons::Skin, // the out row's glyphs: the device it sends to
    allow_analog_mode: bool,        // offer the Analog press mode: Lean / Touch Zones always;
                                    // Remapper / Map Action only with an analog input
    allow_order: bool,              // Remapper only: Sequence press mode + the "in order" toggle
                                    // on the in pill
    reorder_enabled: bool,          // sense a drag on the body for reorder
    drag_offset_y: f32,             // visual lift (paint offset) while dragging this card
    nav_scope: &str,                // nav-temp key scope: "mappings" / "lean_left" / "lean_right"
                                    // — disambiguates the two Lean lists sharing one node
    has_curve_below: bool,          // a response-curve section is rendered flush below this card
                                    // → square the bottom corners so the two read as ONE card
    conflict: Option<&CardConflict>, // Some → another card also drives one of this card's out
                                     // pins; paint a ⚠ badge + amber outline (Issue: silent override)
    row_edit: Option<RowEdit>,       // Some (Remapper) → the in / out rows open the picker on
                                     // click and the reorder drag moves to a right-edge grip
) -> MappingCardResult {
    // ── Figma palette ─────────────────────────────────────────────────────
    const C_CARD_BG:   Color32 = Color32::from_rgb(0x2D, 0x2D, 0x2D);  // outer
    const C_BORDER:    Color32 = Color32::BLACK;
    const C_BODY_BG:   Color32 = Color32::from_rgb(0x3C, 0x3C, 0x3C);  // body
    const C_PILL_DARK: Color32 = Color32::from_rgb(0x1B, 0x1B, 0x1B);  // time-gap left
    const C_PILL_MID:  Color32 = Color32::from_rgb(0x4A, 0x4A, 0x4A);  // value box / toggle pill
    const C_CHECK_BG:  Color32 = Color32::from_rgb(0xD9, 0xD9, 0xD9);  // checkbox
    const C_INOUT_BG:  Color32 = Color32::from_rgb(0x76, 0x76, 0x76);  // in/out chip
    const C_ORDER_BG:  Color32 = Color32::from_rgb(0x2C, 0x5A, 0x8C);  // in chip, "in order" on
    const C_TEXT:      Color32 = Color32::WHITE;

    // Card width is parameterized to fill the parent body. The mockup card
    // is 358 wide at design scale; we scale all internal positions by the
    // ratio of actual to design width so the layout stays pixel-correct.
    const DESIGN_W: f32 = 358.0;
    const RADIUS: f32 = 5.0;
    const TEXT_SIZE_HEADER: f32 = 13.0;
    const TEXT_SIZE_INOUT:  f32 = 11.0;
    const TEXT_SIZE_VALUE:  f32 = 13.0;
    // Use available width capped at design size + leave space for the
    // module's scrollbar on the right. The parent body is REMAP_DESIGN_W
    // wide; the scrollbar takes ~7px on the right, plus we want a small
    // visual gap.
    let card_w = ui.available_width().min(DESIGN_W).max(280.0);
    let _ = TEXT_SIZE_VALUE;

    let s = card_w / DESIGN_W;

    // Measure chord rows so the card can grow vertically when a chord wraps.
    // chip_size = 26*s, gap = 6*s, plus = 12*s; row width budget is from
    // `chord_x_start` (62*s) to `card_w - 5*s` on the right edge — less the
    // reorder grip, on a card that has one.
    let grip_w = if row_edit.is_some() { GRIP_DESIGN_W * s } else { 0.0 };
    let chip_size = 26.0 * s;
    let chord_gap = 6.0 * s;
    let plus_w = 12.0 * s;
    let chord_x_start = 62.0 * s;
    let chord_avail_w = (card_w - 5.0 * s - grip_w) - chord_x_start;
    let row_pitch_y = (chip_size + 6.0 * s).max(32.0 * s);

    // The output list's timing (`out_gap` / `out_dur`): a gap shows as a wider
    // separator carrying its ms in place of the "+", an own duration as a
    // badge on its chip. A Lean card draws its outputs in the first row.
    let timed_row_in = out_pins.is_none() && mapping.contains_key("out");
    let timing = crate::kbm_picker::TimedChord::from_params(
        if timed_row_in { in_pins.to_vec() } else { out_pins.unwrap_or(&[]).to_vec() },
        mapping.get(flexinput_engine::eval::OUT_GAP_KEY),
        mapping.get(flexinput_engine::eval::OUT_DUR_KEY),
    );
    // A gap is a stopwatch with its time under it.
    let gap_ctx = ui.ctx().clone();
    let gap_w = |ms: f32| super::gap_marker_width(&gap_ctx, chip_size, ms).max(plus_w);
    // The gap before item `i` of a row, if that row is the timed one.
    let gap_at = |is_in: bool, i: usize| -> f32 {
        if is_in == timed_row_in { timing.gaps.get(i).copied().unwrap_or(0.0) } else { 0.0 }
    };

    // A chip's own width: an icon's square, a text pill's label plus its
    // padding — never more than a whole row, which is as much as the painter
    // will ever give it. Measuring real widths (not `chip_size` for every
    // chip) is what makes a long layer name take its own row, and what keeps
    // the card's height honest about it.
    let measure_painter = ui.painter().clone();
    let chip_w = |p: &str, is_in: bool| -> f32 {
        let skin = if is_in { skin } else { out_skin };
        super::chip_natural_width(&measure_painter, p, chip_size, skin).min(chord_avail_w)
    };

    let measure_rows = |pins: &[String], is_in: bool| -> usize {
        let mut rows = 1usize;
        let mut x = 0.0f32;
        let mut first = true;
        for (i, p) in pins.iter().enumerate() {
            if matches!(p.as_str(), "touchpad_any") { continue; }
            let gap = gap_at(is_in, i);
            let sep = if gap > 0.0 { gap_w(gap) } else { plus_w };
            let next_w = chip_w(p, is_in) + if first && gap <= 0.0 { 0.0 } else { sep + chord_gap };
            if !first && x + next_w > chord_avail_w {
                rows += 1;
                x = chip_w(p, is_in) + chord_gap; // next row starts with this chip
            } else {
                x += next_w;
                if !first { /* already counted */ }
                x += chord_gap;
            }
            first = false;
        }
        rows.max(1)
    };

    let in_rows  = measure_rows(in_pins, true);
    let out_rows = out_pins.map(|p| measure_rows(p, false)).unwrap_or(0);

    // Header strip is 31px; each chord row reserves `row_pitch_y` of body
    // space; bottom padding ~8px. Map Action has no out row.
    let header_h = 31.0 * s;
    let bottom_pad = 8.0 * s;
    let body_h = in_rows as f32 * row_pitch_y
        + if out_pins.is_some() { out_rows as f32 * row_pitch_y } else { 0.0 }
        + bottom_pad;
    let card_h = header_h + body_h;
    let (natural_rect, _) = ui.allocate_exact_size(
        egui::vec2(card_w, card_h),
        egui::Sense::hover(),
    );
    // While this card is being dragged for reorder, lift its *painted* and
    // *interactive* geometry by `drag_offset_y` so it visually follows the
    // pointer, while the layout slot it vacated stays reserved (the caller
    // opens the insertion gap elsewhere). Layout-affecting code keeps using
    // `natural_rect`; everything visual uses the lifted `card_rect`.
    let card_rect = natural_rect.translate(egui::vec2(0.0, drag_offset_y));
    let card_origin = card_rect.min;
    // Intersect with the parent's clip rect so we don't paint outside the
    // body's visible band (otherwise layout-mode preview leaks card shapes
    // above/below the container, since visual-transform doesn't clip
    // descendant painter shapes).
    let painter_clip = ui.clip_rect().intersect(card_rect);
    let painter = ui.painter().with_clip_rect(painter_clip);

    // ── Paint outer card + body fill ──────────────────────────────────────
    // When a response-curve section is drawn flush below, square the bottom
    // corners (both outer frame + body fill) so the section's frame closes the
    // card off — the two share one continuous border.
    let radius_i = RADIUS as u8;
    let outer_cr = if has_curve_below {
        egui::CornerRadius { nw: radius_i, ne: radius_i, sw: 0, se: 0 }
    } else {
        egui::CornerRadius::same(radius_i)
    };
    painter.rect(
        card_rect,
        outer_cr,
        crate::settings::tinted(C_CARD_BG),
        egui::Stroke::new(1.0_f32, C_BORDER),
        egui::epaint::StrokeKind::Inside,
    );
    // Body fills the bottom portion (header strip is whatever sits above).
    let body_top_y = 31.0 * s;
    let body_rect = egui::Rect::from_min_max(
        card_origin + egui::vec2(0.0, body_top_y),
        card_origin + egui::vec2(card_w, card_h),
    );
    let body_cr = if has_curve_below { egui::CornerRadius::ZERO } else { egui::CornerRadius::same(radius_i) };
    painter.rect_filled(body_rect, body_cr, crate::settings::tinted(C_BODY_BG));
    // Square off the body's top corners by overpainting the top edge with a
    // small rect — the rounded radius lives only on the bottom of the card.
    painter.rect_filled(
        egui::Rect::from_min_size(body_rect.min, egui::vec2(card_w, RADIUS)),
        0.0,
        crate::settings::tinted(C_BODY_BG),
    );

    // Helpers: `at` scales a (Figma x,y) into painter space; `sz` scales a
    // (Figma w,h) size. `s` is the design-to-actual scale factor (see above).
    let at = |x: f32, y: f32| card_origin + egui::vec2(x * s, y * s);
    let sz = |w: f32, h: f32| egui::vec2(w * s, h * s);

    let mut changed = false;
    let mut delete_clicked = false;

    // ── Gamepad-nav selection state for this card ───────────────────────────
    // The nav driver publishes (pass, selected_idx, entered) keyed by node id,
    // and (pass, field) for the focused header field. We glow the selected card
    // and (when entered) the focused field; field rects are captured below as
    // each control is laid out, indexed by nav field id: 0-3 = [press-mode,
    // time-gap, hold, turbo], 8 = the in pill's "in order" toggle. (4-7 are the
    // response-curve section's, which publishes its own rects.)
    // Viewport-agnostic nav pass so the card highlight shows in the config
    // overlay's own viewport (see `crate::widgets::nav_pass`). Distinct from the
    // local `pass` used below to publish the card RECTS (a same-viewport channel).
    let cur_pass = crate::widgets::nav_pass(ui.ctx());
    let (nav_card_sel, nav_card_entered) = ui.ctx()
        .data(|d| d.get_temp::<(u64, usize, bool)>(egui::Id::new(("gp_nav_remap_card", node_id.0, nav_scope))))
        .filter(|(p, _, _)| cur_pass.saturating_sub(*p) <= 1)
        .map(|(_, i, e)| (Some(i), e))
        .unwrap_or((None, false));
    let nav_card_field: Option<u64> = ui.ctx()
        .data(|d| d.get_temp::<(u64, u64)>(egui::Id::new(("gp_nav_remap_card_field", node_id.0, nav_scope))))
        .filter(|(p, _)| cur_pass.saturating_sub(*p) <= 1)
        .map(|(_, f)| f);
    let nav_this = nav_card_sel == Some(mapping_idx);
    // Picked up by the pad to move (`RemapMove`): its grip lights as a drag's.
    let nav_moving = ui.ctx()
        .data(|d| d.get_temp::<(u64, usize)>(egui::Id::new(("gp_nav_remap_card_moving", node_id.0, nav_scope))))
        .filter(|(p, _)| cur_pass.saturating_sub(*p) <= 1)
        .is_some_and(|(_, i)| i == mapping_idx);
    let mut nav_field_rects = [egui::Rect::NOTHING; 9];

    // Helper to paint a button background with idle + hover states. Matches
    // the visual weight of the header pills so × and mode read as buttons.
    let paint_button_bg = |painter: &egui::Painter, r: egui::Rect, hovered: bool| {
        painter.rect_filled(r, 3.0, crate::settings::tinted(C_PILL_MID)); // idle fill
        if hovered {
            painter.rect_filled(r, 3.0, Color32::from_white_alpha(28));
        }
    };

    // ── × delete button: (5,5,20×20) ───────────────────────────────────────
    {
        let r = egui::Rect::from_min_size(at(5.0, 5.0), sz(20.0, 20.0));
        let resp = ui.interact(r, ui.id().with(("del", mapping_idx)), egui::Sense::click());
        paint_button_bg(&painter, r, resp.hovered());
        painter.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            "×",
            crate::settings::ui_font(16.0 * s),
            C_TEXT,
        );
        if resp.clicked() { delete_clicked = true; }
    }

    // ── Press-mode glyph button: (33,5,20×20) ─────────────────────────────
    let mode_now = mapping.get("mode").and_then(|v| v.as_str()).unwrap_or("down").to_string();
    {
        let glyph = remapper_press_mode_glyph(&mode_now);
        let r = egui::Rect::from_min_size(at(33.0, 5.0), sz(20.0, 20.0));
        nav_field_rects[0] = r;
        let resp = ui.interact(r, ui.id().with(("pm", mapping_idx)),
            egui::Sense::click()).on_hover_text(
                format!("Press mode: {}", remapper_press_mode_label(&mode_now)));
        paint_button_bg(&painter, r, resp.hovered());
        painter.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            glyph,
            crate::settings::ui_font(15.0 * s),
            C_TEXT,
        );
        // Scoped via ui.id() so it inherits the caller's push_id (e.g. each
        // lean section pushes (side, idx) — without this, Lean Left[0] and
        // Lean Right[0] popups collide on the same global id.
        let popup_id = ui.id().with(("fxi_press_mode_popup", mapping_idx));
        if resp.clicked() { egui::Popup::toggle_id(ui.ctx(), popup_id); }
        let mut picked: Option<&'static str> = None;
        popup_below_widget(
            &resp, popup_id,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_min_width(140.0);
                let mut options: Vec<(&'static str, &'static str, &'static str)> = vec![
                    ("down",       "↓", "Normal (gate)"),
                    ("short",      "↕", "Short press"),
                    ("long",       "⇓", "Long press"),
                    ("double",     "↡", "Double tap"),
                    ("on_press",   "↧", "On press"),
                    ("on_release", "↥", "On release"),
                ];
                if allow_order {
                    options.push(("sequence", "⇉", "Sequence"));
                }
                if allow_analog_mode {
                    options.push(("analog", "∿", "Analog"));
                }
                // A sequence needs steps: two or more inputs, or one analog
                // input (move off zero, then reach the threshold in time).
                let sequence_ok = in_pins.len() >= 2 || (in_pins.len() == 1
                    && flexinput_engine::pin_is_analog_input(&in_pins[0]));
                for (val, g, label) in options {
                    let enabled = val != "sequence" || sequence_ok;
                    let resp = ui.add_enabled(enabled,
                        egui::Button::selectable(mode_now == val, format!("{g}  {label}")))
                        .on_disabled_hover_text(
                            "Sequence needs two or more inputs, or a single stick direction or trigger.");
                    if resp.clicked() { picked = Some(val); }
                }
            },
        );
        if let Some(new_mode) = picked {
            if new_mode == "down" {
                mapping.remove("mode");
                mapping.remove("window_ms");
                mapping.remove("sustain");
            } else {
                mapping.insert("mode".to_string(), Value::String(new_mode.to_string()));
                if !mapping.contains_key("window_ms") {
                    mapping.insert("window_ms".to_string(), serde_json::json!(200.0));
                }
            }
            changed = true;
            egui::Popup::close_id(ui.ctx(), popup_id);
        }
    }

    // "In order" (Remapper only): whether the toggle does anything for this card
    // (engine rule — not analog, not a touchpad output, 2+ inputs) and its state.
    let order_applies = allow_order
        && flexinput_engine::in_order_applies(&Value::Object(mapping.clone()));
    let in_order_on = order_applies
        && mapping.get("in_order").and_then(|v| v.as_bool()).unwrap_or(false);

    // ── time gap pill: outer (61,5,137×20), valuebox (135,5,63×20) ────────
    let turbo_on = mapping.get("turbo").and_then(|v| v.as_bool()).unwrap_or(false);
    // Which of time gap / Hold / Turbo do anything as the card is set, and
    // what — greyed when not, and said in each one's tooltip either way.
    let opts = CardOptions::of(&Value::Object(mapping.clone()), allow_order);
    let gap_applies = opts.gap_applies;
    let turbo_applies = opts.turbo_applies;
    {
        let outer = egui::Rect::from_min_size(at(61.0, 5.0), sz(137.0, 20.0));
        let value_box = egui::Rect::from_min_size(at(61.0 + 74.0, 5.0), sz(63.0, 20.0));
        nav_field_rects[1] = value_box;
        let alpha = if gap_applies { 255 } else { 77 };
        let mul = |c: Color32| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha);
        painter.rect_filled(outer, RADIUS, mul(C_PILL_DARK));
        painter.rect_filled(value_box, RADIUS, mul(C_PILL_MID));
        painter.text(
            at(61.0 + 5.0, 5.0 + 10.0),
            egui::Align2::LEFT_CENTER,
            "time gap",
            crate::settings::ui_font(TEXT_SIZE_HEADER * s),
            mul(C_TEXT),
        );
        let label = egui::Rect::from_min_max(outer.min, egui::pos2(value_box.min.x, outer.max.y));
        ui.interact(label, ui.id().with(("gap_label", mapping_idx)), egui::Sense::hover())
            .on_hover_text(&opts.gap_tip);
        // Editable value: a tiny DragValue sized to the value_box.
        let mut gap_ms = mapping.get("window_ms").and_then(|v| v.as_f64()).unwrap_or(200.0) as f32;
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(value_box)
                .layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        child.add_enabled_ui(gap_applies, |ui| {
            ui.spacing_mut().interact_size.y = 18.0 * s;
            let resp = ui.add(
                egui::DragValue::new(&mut gap_ms)
                    .speed(5.0).range(1.0f32..=5000.0)
                    .custom_formatter(|n, _| format!("{n:.0} ms")),
            ).on_hover_text(&opts.gap_tip).on_disabled_hover_text(&opts.gap_tip);
            if resp.changed() {
                if let Some(n) = serde_json::Number::from_f64(gap_ms as f64) {
                    mapping.insert("window_ms".to_string(), Value::Number(n));
                    changed = true;
                }
            }
        });
    }

    // ── hold pill: (206,5,62×20), checkbox at +(45,3,14×14) ──────────────
    // In `analog` mode, `hold` toggles short-tap vs long-tap pulse trains. On an
    // "in order" chord: normal / long — the output stays on while the last input
    // is held, after the earlier ones are let go; short / double — the earlier
    // inputs stay held in the game throughout (only the last one is taken).
    // A Normal card with timed outputs: Hold makes the sequence one you have
    // to hold through.
    let hold_applies = opts.hold_applies;
    {
        let outer = egui::Rect::from_min_size(at(206.0, 5.0), sz(62.0, 20.0));
        let cb_rect = egui::Rect::from_min_size(at(206.0 + 45.0, 5.0 + 3.0), sz(14.0, 14.0));
        nav_field_rects[2] = outer;
        let alpha = if hold_applies { 255 } else { 77 };
        let mul = |c: Color32| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha);
        painter.rect_filled(outer, RADIUS, mul(C_PILL_MID));
        painter.text(
            at(206.0 + 5.0, 5.0 + 10.0),
            egui::Align2::LEFT_CENTER,
            "hold",
            crate::settings::ui_font(TEXT_SIZE_HEADER * s),
            mul(C_TEXT),
        );
        painter.rect_filled(cb_rect, 3.0, mul(C_CHECK_BG));
        let mut hold = mapping.get("sustain").and_then(|v| v.as_bool()).unwrap_or(false);
        if hold {
            painter.rect_filled(cb_rect.shrink(3.0 * s), 1.0, mul(C_PILL_DARK));
        }
        let mut resp = ui.interact(outer, ui.id().with(("hold", mapping_idx)),
            if hold_applies { egui::Sense::click() } else { egui::Sense::hover() });
        resp = resp.on_hover_text(&opts.hold_tip);
        if hold_applies && resp.clicked() {
            hold = !hold;
            mapping.insert("sustain".to_string(), Value::Bool(hold));
            changed = true;
        }
    }

    // ── turbo pill: (274,5,80×20), checkbox at +(63,3,14×14) ──────────────
    {
        let outer = egui::Rect::from_min_size(at(274.0, 5.0), sz(80.0, 20.0));
        let cb_rect = egui::Rect::from_min_size(at(274.0 + 63.0, 5.0 + 3.0), sz(14.0, 14.0));
        nav_field_rects[3] = outer;
        let alpha = if turbo_applies { 255 } else { 77 };
        let mul = |c: Color32| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha);
        painter.rect_filled(outer, RADIUS, mul(C_PILL_MID));
        painter.text(
            at(274.0 + 5.0, 5.0 + 10.0),
            egui::Align2::LEFT_CENTER,
            "turbo",
            crate::settings::ui_font(TEXT_SIZE_HEADER * s),
            mul(C_TEXT),
        );
        painter.rect_filled(cb_rect, 3.0, mul(C_CHECK_BG));
        // Effective turbo is off when the mode doesn't support it; clear a
        // stale stored `turbo:true` so it can't silently affect the engine.
        let mut turbo = turbo_on && turbo_applies;
        if turbo_on && !turbo_applies {
            mapping.remove("turbo");
            changed = true;
        }
        if turbo {
            painter.rect_filled(cb_rect.shrink(3.0 * s), 1.0, mul(C_PILL_DARK));
        }
        let mut resp = ui.interact(outer, ui.id().with(("turbo", mapping_idx)),
            if turbo_applies { egui::Sense::click() } else { egui::Sense::hover() });
        resp = resp.on_hover_text(&opts.turbo_tip);
        if turbo_applies && resp.clicked() {
            turbo = !turbo;
            mapping.insert("turbo".to_string(), Value::Bool(turbo));
            changed = true;
        }
    }

    // ── in / out label pill (label + arrow) ───────────────────────────────
    let draw_io_pill = |label: &str, ox: f32, oy: f32| {
        let r = egui::Rect::from_min_size(at(ox, oy), sz(48.0, 20.0));
        painter.rect_filled(r, RADIUS, crate::settings::tinted(C_INOUT_BG));
        painter.text(
            at(ox + 4.0, oy + 10.0),
            egui::Align2::LEFT_CENTER,
            label,
            crate::settings::ui_font(TEXT_SIZE_INOUT * s),
            C_TEXT,
        );
        painter.text(
            at(ox + 29.0, oy + 10.0),
            egui::Align2::LEFT_CENTER,
            "→",
            crate::settings::ui_font(13.0 * s),
            C_TEXT,
        );
    };
    // The in pill doubles as the Remapper's "in order" toggle (the header has no
    // room left). On, it reads "in order" — accented, without the arrow, which
    // doesn't fit — and the in chips join with › instead of +. Its click is
    // registered after the body drag handle below so it sits on top of it.
    let in_pill_rect = egui::Rect::from_min_size(at(5.0, 40.0), sz(48.0, 20.0));
    if in_order_on {
        painter.rect_filled(in_pill_rect, RADIUS, C_ORDER_BG);
        painter.text(
            in_pill_rect.center(),
            egui::Align2::CENTER_CENTER,
            "in order",
            crate::settings::ui_font(TEXT_SIZE_INOUT * s),
            C_TEXT,
        );
    } else {
        draw_io_pill("in", 5.0, 40.0);
    }
    if order_applies {
        nav_field_rects[8] = in_pill_rect;
    }
    let in_sep = if in_order_on || mode_now == "sequence" { "›" } else { "+" };

    // ── chord chip row (painter-driven, wrap on overflow) ─────────────────
    // Each chip is `chip_size` square. Label pill center is at y=50 (in row)
    // and y=82 (out row); chord chip center matches by anchoring chip top-y
    // = label-pill top-y - 3 (since chip is 6px taller than pill, half of
    // that = 3 puts both centers at the same y).
    let chord_y_in = 37.0 * s;    // = label_y(40) - 3, center at y=50
    let chord_y_out_first = 69.0 * s; // = label_y(72) - 3, center at y=82

    let chord_painter = painter.clone();
    // Rects of the in-row's MIDI chips, for the channel popup below. Collected
    // while painting because that is the only place a chip's geometry exists —
    // the row wraps, and a chip's width depends on what was drawn.
    let mut midi_in_chips: Vec<(usize, egui::Rect)> = Vec::new();
    let mut midi_out_chips: Vec<(usize, egui::Rect)> = Vec::new();
    // Every chip that paints a name instead of a glyph — `(out row?, index in
    // its row, its rect, the WHOLE name)`. A long one (a sub-patch layer's
    // "General purpose with Two-way LS curve v2 › Layer 1 — Toggle") is cut to
    // the row, and this is what the card uses to say it whole on hover.
    let mut named_chips: Vec<(bool, usize, egui::Rect, String)> = Vec::new();
    // The right edge a chip may paint up to; the row's budget in one number.
    let chord_right = chord_x_start + chord_avail_w;

    let mut render_chord_row_painter = |row_y_start: f32, pins: &[String], sep: &str, is_in: bool| {
        let mut cur_x = chord_x_start;
        let mut row_y = row_y_start;
        let mut first = true;
        for (pin_idx, p) in pins.iter().enumerate() {
            let render_id: &str = match p.as_str() {
                "touchpad_left"   => "touch_left",
                "touchpad_center" => "touch_center",
                "touchpad_right"  => "touch_right",
                "touchpad_any"    => continue, // shown as the click overlay
                other => other,
            };
            // A gap before this chip replaces its "+" with the wait, and
            // shows even at the start of a row: it's timing, not a joiner.
            let gap = gap_at(is_in, pin_idx);
            let sep_w = if gap > 0.0 { gap_w(gap) } else { plus_w };
            // Width this chip wants (incl. its leading "+", if any).
            let nat = chip_w(p, is_in);
            let prefix = if first && gap <= 0.0 { 0.0 } else { sep_w + chord_gap };
            // Wrap to the next row if this chip doesn't fit. The first chip
            // on a wrapped row drops its "+", since the prior row ended
            // with the trailing chip already.
            if !first && cur_x - chord_x_start + prefix + nat > chord_avail_w {
                row_y += row_pitch_y;
                cur_x = chord_x_start;
                first = true;
            }
            if gap > 0.0 {
                let w = super::gap_marker_width(ui.ctx(), chip_size, gap);
                super::paint_gap_marker(&chord_painter, ui.ctx(),
                    card_origin + egui::vec2(cur_x + (sep_w - w) * 0.5, row_y), chip_size, gap);
                cur_x += sep_w + chord_gap;
            } else if !first {
                chord_painter.text(
                    card_origin + egui::vec2(cur_x + plus_w * 0.5, row_y + chip_size * 0.5),
                    egui::Align2::CENTER_CENTER,
                    sep,
                    crate::settings::ui_font(chip_size * 0.5),
                    Color32::WHITE,
                );
                cur_x += plus_w + chord_gap;
            }
            first = false;
            let chip_top_left = card_origin + egui::vec2(cur_x, row_y);
            // The room left on this row: a name longer than that is cut with
            // "…" in the middle, so the card never has text running off its
            // edge — and its chip's tooltip carries the whole of it.
            let max_w = (chord_right - cur_x).max(chip_size.min(chord_avail_w));
            let painted_w = paint_chord_chip_fit(
                &chord_painter, ui.ctx(), chip_top_left, chip_size, render_id,
                if is_in { skin } else { out_skin }, Color32::WHITE, max_w,
            );
            if let Some(full) = super::chip_full_label(render_id, if is_in { skin } else { out_skin }) {
                // A MIDI note's pill already answers to the channel editor, and
                // says so in its own tooltip; it needs no second one.
                if !flexinput_core::midi::is_midi_pin(render_id) {
                    named_chips.push((!is_in, pin_idx,
                        egui::Rect::from_min_size(chip_top_left, egui::vec2(painted_w, chip_size)),
                        full));
                }
            }
            // Its own duration, as a badge in the chip's corner.
            if is_in == timed_row_in {
                if let Some(ms) = timing.durs.get(pin_idx).copied().flatten() {
                    super::paint_dur_badge(&chord_painter,
                        egui::Rect::from_min_size(chip_top_left, egui::vec2(painted_w, chip_size)), ms);
                }
            }
            if flexinput_core::midi::is_midi_pin(p) {
                let rect = egui::Rect::from_min_size(chip_top_left, egui::vec2(painted_w, chip_size));
                // The in row offers a channel (including "any"); the out row
                // offers a channel and what this card sends on it.
                if is_in {
                    if flexinput_core::midi::parse_pin(p).is_some_and(|m| m.channel().is_some()) {
                        midi_in_chips.push((pin_idx, rect));
                    }
                } else {
                    midi_out_chips.push((pin_idx, rect));
                }
            }
            cur_x += painted_w + chord_gap;
        }
    };

    render_chord_row_painter(chord_y_in, in_pins, in_sep, true);
    if let Some(out_pins) = out_pins {
        // Out row starts after the in row's actual wrapped height — keep
        // label pill paired with the first chip on the row.
        let out_label_y = 40.0 * s + in_rows as f32 * row_pitch_y - 32.0 * s + 32.0 * s;
        let out_label_design_y = (40.0 + in_rows as f32 * 32.0) / s;
        let _ = out_label_y;
        let _ = out_label_design_y;
        // Simpler: derive out row's start-y from in_rows so wrap pushes
        // the out row down by exactly one row pitch per extra in-row.
        let extra = (in_rows as f32 - 1.0) * row_pitch_y;
        draw_io_pill("out", 5.0, 72.0 + extra / s);
        render_chord_row_painter(chord_y_out_first + extra, out_pins, "+", false);
    }
    drop(render_chord_row_painter);

    // The names a row's chips carry, in full — the whole of a layer name that
    // had to be cut to fit the card. `is_in` picks the row.
    let row_names = |is_in: bool| -> String {
        named_chips.iter()
            .filter(|(out, _, _, _)| *out != is_in)
            .map(|(_, _, _, full)| full.as_str())
            .collect::<Vec<_>>()
            .join(" + ")
    };

    // ── Reorder handle, and (RowEdit) the in / out rows as picker buttons ───
    // On a plain card the whole body strip (below the 31px header) is the drag
    // handle: the header keeps its own button interactions and the body chips
    // are paint-only, so there's no conflict. On a RowEdit card a click on a
    // row opens the picker on that side instead, so the drag moves to a grip
    // on the right edge. Either way the "in order" pill and the MIDI chips
    // register after this, on top of it.
    let mut row_clicked: Option<crate::kbm_picker::PickStage> = None;
    let drag_handle = match row_edit {
        None if reorder_enabled => {
            let handle_rect = egui::Rect::from_min_max(
                card_origin + egui::vec2(0.0, body_top_y),
                card_rect.max,
            );
            let resp = ui.interact(
                handle_rect,
                ui.id().with(("card_drag", mapping_idx)),
                egui::Sense::click_and_drag(),
            );
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
            Some(resp)
        }
        None => None,
        Some(edit) => {
            use crate::kbm_picker::PickStage;
            let accent = ui.visuals().selection.stroke.color;
            let body_top = card_origin.y + body_top_y;
            let rows_right = card_rect.right() - grip_w;
            // The in rows end halfway between the last in chip and the out
            // pill (y = 66 on a one-row input), wherever wrapping put them.
            let split = match out_pins {
                Some(_) => card_origin.y + 66.0 * s + (in_rows as f32 - 1.0) * row_pitch_y,
                None => card_rect.bottom(),
            };
            // Each row that shows a pickable side, and the side it asks for.
            let mut bands = Vec::new();
            if let Some(stage) = edit.in_row {
                bands.push(("row_in", stage, egui::Rect::from_min_max(
                    egui::pos2(card_rect.left(), body_top), egui::pos2(rows_right, split))));
            }
            if let (Some(_), Some(stage)) = (out_pins, edit.out_row) {
                bands.push(("row_out", stage, egui::Rect::from_min_max(
                    egui::pos2(card_rect.left(), split), egui::pos2(rows_right, card_rect.bottom()))));
            }
            for (tag, stage, band) in bands {
                let tip = match stage {
                    PickStage::Input => "Click to change the input",
                    PickStage::Output => "Click to change the output",
                };
                // On a picker card the whole row is one click target, so this is
                // where a chip cut to fit the card says its whole name.
                let names = row_names(stage == PickStage::Input);
                let tip = if names.is_empty() { tip.to_string() } else { format!("{tip}\n{names}") };
                let resp = ui.interact(band, ui.id().with((tag, mapping_idx)), egui::Sense::click())
                    .on_hover_text(tip);
                let mark = band.shrink(2.0 * s);
                if resp.hovered() {
                    painter.rect_filled(mark, 4.0, Color32::from_white_alpha(14));
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                // The side the open picker is changing.
                if edit.active == Some(stage) {
                    painter.rect_stroke(mark, 4.0, egui::Stroke::new(1.5_f32, accent),
                        egui::epaint::StrokeKind::Inside);
                }
                if resp.clicked() {
                    row_clicked = Some(stage);
                }
            }
            // The grip: a column of dots down the body's right edge. While a
            // filter hides cards it stays, dimmed, and says why it won't move.
            let grip = egui::Rect::from_min_max(egui::pos2(rows_right, body_top), card_rect.right_bottom());
            let grip_id = ui.id().with(("card_drag", mapping_idx));
            let resp = if reorder_enabled {
                ui.interact(grip, grip_id, egui::Sense::click_and_drag())
                    .on_hover_text("Drag to reorder")
            } else {
                ui.interact(grip, grip_id, egui::Sense::hover())
                    .on_hover_text("Clear the filter to reorder the cards")
            };
            let mouse_live = reorder_enabled && (resp.hovered() || resp.dragged());
            if mouse_live {
                ui.ctx().set_cursor_icon(if resp.dragged() {
                    egui::CursorIcon::Grabbing
                } else {
                    egui::CursorIcon::Grab
                });
            }
            let live = mouse_live || nav_moving;
            if live {
                painter.rect_filled(grip.shrink(2.0 * s), 3.0, Color32::from_white_alpha(16));
            }
            // Held up by the pad: which ways it goes.
            if nav_moving {
                let font = crate::settings::ui_font(8.0 * s);
                painter.text(egui::pos2(grip.center().x, grip.top() + 7.0 * s), egui::Align2::CENTER_CENTER,
                    "▲", font.clone(), accent);
                painter.text(egui::pos2(grip.center().x, grip.bottom() - 7.0 * s), egui::Align2::CENTER_CENTER,
                    "▼", font, accent);
            }
            let dot = if live {
                crate::settings::tinted_gray(230)
            } else if reorder_enabled {
                crate::settings::tinted_gray(150)
            } else {
                crate::settings::tinted_gray(85)
            };
            let pitch = 5.0 * s;
            let rows = ((grip.height() - 10.0 * s) / pitch).floor().clamp(2.0, 6.0) as usize;
            let c = grip.center();
            for i in 0..rows {
                let y = c.y + (i as f32 - (rows - 1) as f32 * 0.5) * pitch;
                for x in [c.x - 2.5 * s, c.x + 2.5 * s] {
                    painter.circle_filled(egui::pos2(x, y), 1.2 * s, dot);
                }
            }
            reorder_enabled.then_some(resp)
        }
    };

    // ── "in order" toggle click (on top of the drag handle) ──────────────────
    if order_applies {
        let one_input_move = in_pins.len() == 1;
        let tip = match (mode_now == "sequence", in_order_on) {
            (true, false) if one_input_move =>
                "The move toward the threshold passes through to the game.\n\
                 Click to hold it back until it reaches the threshold in time.",
            (true, true) if one_input_move =>
                "The move toward the threshold is held back from the game until it \
                 reaches the threshold. If the time gap runs out first, it comes \
                 back late.\nClick to let it pass through.",
            (false, false) =>
                "In order: off. These inputs match in any order.\n\
                 Click to require this order, like a mode shift.",
            (false, true) =>
                "In order: on. These inputs must go down in this order, like a mode \
                 shift: the earlier ones reach the game as usual until the last one \
                 completes the chord, and come back when it's let go. Hold and Turbo \
                 change this per press mode — hover them for details.\n\
                 Click to match in any order.",
            (true, false) =>
                "Sequence steps pass through to the game as they're pressed.\n\
                 Click to hold earlier steps back until the sequence completes.",
            (true, true) =>
                "Earlier steps are held back from the game until the sequence \
                 completes. If the time gap runs out, they come back late.\n\
                 Click to let them pass through.",
        };
        let resp = ui.interact(in_pill_rect, ui.id().with(("in_order", mapping_idx)),
            egui::Sense::click()).on_hover_text(tip);
        if resp.hovered() {
            painter.rect_filled(in_pill_rect, RADIUS, Color32::from_white_alpha(28));
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            if in_order_on {
                mapping.remove("in_order");
            } else {
                mapping.insert("in_order".to_string(), Value::Bool(true));
            }
            changed = true;
        }
    }

    // ── MIDI chips: click to open the MIDI editor (on top of the drag handle)
    // A chip is tuned in the app-owned MIDI editor WINDOW, not a popup here: a
    // popup opened from a card pinned to the config overlay rendered in the main
    // window (behind the game), and a pad could not walk it. Kept by index for
    // the nav ring: field 100 + i is in-chip i, field 200 + i out-chip i.
    let mut midi_chip_clicked: Option<(bool, usize)> = None;
    let mut midi_chip_rects: Vec<(u64, egui::Rect)> = Vec::new();
    for (side_out, chips) in [(false, &midi_in_chips), (true, &midi_out_chips)] {
        let pins: &[String] = if side_out { out_pins.unwrap_or(&[]) } else { in_pins };
        for &(pin_idx, chip_rect) in chips.iter() {
            let Some(pin_id) = pins.get(pin_idx) else { continue };
            // A chip with nothing to tune (transport, SysEx) isn't offered.
            if midi_chip_rows(pin_id, side_out).is_empty() { continue; }
            midi_chip_rects.push((if side_out { 200 } else { 100 } + pin_idx as u64, chip_rect));
            let id = ui.id().with(("fxi_midi_chip", mapping_idx, side_out, pin_idx));
            let hint = if side_out {
                "Click for channel and what this card sends."
            } else {
                "Click to change the channel it listens on."
            };
            let resp = ui.interact(chip_rect, id, egui::Sense::click())
                .on_hover_text(format!("{}\n{hint}", midi_pin_label(pin_id)));
            if resp.hovered() {
                painter.rect_filled(chip_rect, RADIUS, Color32::from_white_alpha(28));
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                midi_chip_clicked = Some((side_out, pin_idx));
            }
        }
    }

    // ── A chip's whole name, on hover ────────────────────────────────────────
    // A sub-patch layer's name reads "General purpose with Two-way LS curve v2
    // › Layer 1 — Toggle" — far wider than a card's row, so its pill is cut in
    // the middle, and this is the whole of it. Only on a card whose rows aren't
    // picker buttons: a RowEdit card already says its row's names in the band's
    // tooltip, and two tooltips under the cursor read as a stack.
    if row_edit.is_none() {
        for (is_out, pin_idx, rect, full) in named_chips.iter() {
            let id = ui.id().with(("fxi_chip_name", mapping_idx, *is_out, *pin_idx));
            let resp = ui.interact(*rect, id, egui::Sense::hover())
                .on_hover_text(full.as_str());
            if resp.hovered() {
                painter.rect_filled(*rect, RADIUS, Color32::from_white_alpha(18));
            }
        }
    }

    // ── Gamepad-nav selection: PUBLISH global rects (do NOT paint here) ──────
    // The remapper body renders inside a child TSTransform layer; painting onto
    // a foreground layer from in here (and re-locking the ctx graphics RwLock
    // mid-paint) deadlocks epaint. Also `card_rect`/field rects are in the child
    // layer's LOCAL space — painting them directly put the glow far off-screen.
    // So we convert to GLOBAL space and publish; the nav driver (top-level,
    // outside any sublayer) draws the glow + handles auto-scroll.
    if nav_this {
        let to_global = ui.ctx().layer_transform_to_global(ui.layer_id())
            .unwrap_or(egui::emath::TSTransform::IDENTITY);
        let card_g = to_global * card_rect;
        let field_g = nav_card_field
            .and_then(|f| if f >= 100 {
                midi_chip_rects.iter().find(|(id, _)| *id == f).map(|(_, r)| *r)
            } else {
                nav_field_rects.get(f as usize).copied()
            })
            .filter(|fr| fr.is_finite() && fr.width() > 0.5)
            .map(|fr| to_global * fr);
        // Publish the card-list viewport (global) too, so the nav driver can CLIP
        // the card glow to it — a tall expanded card scrolled partly out of view
        // gets its ring cropped at the visible edge instead of spilling past it.
        // With it goes the list's scale (screen px per one of its px): the driver
        // keeps the RS/gyro cursor inside this band and scrolls the list under it,
        // and a speed in screen px is only a distance in list px once divided by it.
        let clip_g = to_global * ui.clip_rect();
        let list_scale = to_global.scaling.max(f32::EPSILON);
        let pass = ui.ctx().cumulative_pass_nr();
        // These rect channels, and the scroll request below, are keyed by
        // viewport as well: the same card can be on screen in the main window
        // and on the config overlay at once, and each copy's rects and scroll
        // are its own. (The pass stamps can't tell them apart: each viewport
        // counts its own passes.)
        let vp = ui.ctx().viewport_id();
        // The focused option's tooltip, as a hover would show it (drawn by
        // the nav driver beside the field's glow).
        let field_tip = match nav_card_field {
            Some(1) => opts.gap_tip.clone(),
            Some(2) => opts.hold_tip.clone(),
            Some(3) => opts.turbo_tip.clone(),
            _ => String::new(),
        };
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                egui::Id::new(("gp_nav_remap_card_tip", vp, node_id.0, nav_scope)),
                (pass, field_tip));
            d.insert_temp(
                egui::Id::new(("gp_nav_remap_card_rects", vp, node_id.0, nav_scope)),
                (pass, card_g, field_g, nav_card_entered));
            d.insert_temp(
                egui::Id::new(("gp_nav_remap_viewport", vp, node_id.0, nav_scope)),
                (pass, clip_g, list_scale));
        });

        // Auto-scroll: if the selected card is outside the visible band, request
        // a body-space scroll so it comes into view. This only touches data,
        // never graphics, so it's deadlock-safe.
        nav_scroll_into_view(ui, node_id.0, card_rect, s);
    }

    // Every card publishes its own global rect keyed by its card id, so a
    // mappings-preview chip jump can ring THIS card on the layout/canvas
    // (`draw_easy_jump_glow` / `draw_canvas_jump_glow`). The nav channel above
    // publishes only the nav-selected card; this is the whole list.
    {
        let cid = mapping.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if !cid.is_empty() {
            let to_global = ui
                .ctx()
                .layer_transform_to_global(ui.layer_id())
                .unwrap_or(egui::emath::TSTransform::IDENTITY);
            let pass = ui.ctx().cumulative_pass_nr();
            let vp = ui.ctx().viewport_id();
            ui.ctx().data_mut(|d| {
                d.insert_temp(
                    egui::Id::new(("fxi_jump_card_rect", vp, node_id.0, nav_scope, cid)),
                    (pass, to_global * card_rect),
                )
            });
            // The ringed card, if this is it: scroll the list to it, the way
            // the nav-selected card is scrolled (the request lands in the
            // widget's own scroll, no pointer gate on the consumer).
            if crate::app::jump_glow_wants(ui.ctx(), node_id.0, nav_scope, cid) {
                nav_scroll_into_view(ui, node_id.0, card_rect, s);
            }
        }
    }

    // ── Output-conflict badge ──────────────────────────────────────────────
    // Another card drives one of this card's out pins; the engine's collector
    // merge keeps only one, so the loser silently does nothing. Ring the card
    // amber and drop a ⚠ in the bottom-right (out-row) corner with a tooltip
    // naming the colliding pin(s) + other module(s).
    if let Some(cf) = conflict {
        const C_WARN: Color32 = Color32::from_rgb(0xF2, 0xB0, 0x2E); // amber
        let warn_cr = if has_curve_below {
            egui::CornerRadius { nw: radius_i, ne: radius_i, sw: 0, se: 0 }
        } else {
            egui::CornerRadius::same(radius_i)
        };
        painter.rect_stroke(
            card_rect, warn_cr,
            egui::Stroke::new(1.5_f32, C_WARN),
            egui::epaint::StrokeKind::Inside,
        );
        let bsz = 18.0 * s;
        // Left of the reorder grip, on a card that has one.
        let badge_rect = egui::Rect::from_min_size(
            card_rect.right_bottom() + egui::vec2(-(bsz + 5.0 * s + grip_w), -(bsz + 5.0 * s)),
            egui::vec2(bsz, bsz),
        );
        painter.circle_filled(badge_rect.center(), bsz * 0.5, Color32::from_black_alpha(160));
        painter.text(
            badge_rect.center(),
            egui::Align2::CENTER_CENTER,
            "⚠",
            crate::settings::ui_font(13.0 * s),
            C_WARN,
        );
        ui.interact(badge_rect, ui.id().with(("conflict", mapping_idx)), egui::Sense::hover())
            .on_hover_text(cf.tooltip());
    }

    // A layer on screen changes or adds this card: framed in its colour.
    crate::layers::tint_card(ui, node_id.0, nav_scope, mapping, natural_rect);

    MappingCardResult {
        delete_clicked, changed,
        drag_handle, rect: natural_rect,
        midi_chip_clicked,
        row_clicked,
    }
}

/// Render a chord (list of pin ids) as chips separated by "+". When any
/// pin is a click-zone variant, the chord is rewritten so the touchpad
/// click icon appears once at the front, then plain zone chips follow:
///   ["touchpad_left", "touchpad_center"]  →  click + zone_L + zone_C
/// rather than the visually heavier zone+overlay-per-chip form.
pub(crate) fn remapper_render_chord(ui: &mut egui::Ui, pins: &[String], skin: crate::canvas::remapper_icons::Skin) {
    use crate::canvas::remapper_icons::Skin;
    let click_zone = |p: &str| matches!(p,
        "touchpad_left" | "touchpad_center" | "touchpad_right" | "touchpad_any");
    let has_click = pins.iter().any(|p| click_zone(p));
    // Synthetic "click" chip rendered from the click-overlay SVG. Only
    // emitted when the chord actually contains click-zone pins.
    let mut first = true;
    let emit_sep = |ui: &mut egui::Ui, first: &mut bool| {
        if !*first {
            ui.label(egui::RichText::new("+").size(crate::settings::ui_size(14.0)).strong().color(Color32::WHITE));
        }
        *first = false;
    };
    if has_click && skin == Skin::Playstation {
        emit_sep(ui, &mut first);
        // Render touchpad_any's icon (the swipe-down SVG) as the click chip.
        remapper_render_chip(ui, "touchpad_any", skin);
    }
    for p in pins {
        // Substitute click-zone pins with their plain-zone equivalents so
        // the click indicator isn't duplicated on every zone chip.
        let render_id: &str = match p.as_str() {
            "touchpad_left"   => "touch_left",
            "touchpad_center" => "touch_center",
            "touchpad_right"  => "touch_right",
            "touchpad_any"    => continue, // already shown as the click chip
            other => other,
        };
        emit_sep(ui, &mut first);
        remapper_render_chip(ui, render_id, skin);
    }
}

#[cfg(test)]
mod row_edit_tests {
    use super::*;
    use crate::canvas::remapper_icons::Skin;
    use crate::kbm_picker::PickStage;

    /// Render one Remapper-style card per frame, the pointer doing `events`
    /// on the last frame. Two quiet frames come first: egui hit-tests against
    /// the widget rects of the frame before.
    fn render(frames: &[Vec<egui::Event>], row_edit: Option<RowEdit>) -> MappingCardResult {
        let ctx = egui::Context::default();
        let mut mapping = serde_json::json!({ "in": ["btn_south"], "out": ["key_space"] })
            .as_object().cloned().unwrap();
        let ins = vec!["btn_south".to_string()];
        let outs = vec!["key_space".to_string()];
        let mut last = None;
        for events in frames {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events: events.clone(),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    last = Some(remapper_mapping_card_pixel(
                        ui, NodeId(0), 0, &mut mapping, &ins, Some(&outs), Skin::Xbox, Skin::Xbox,
                        false, true, true, 0.0, "mappings", false, None, row_edit,
                    ));
                });
            });
        }
        last.expect("the card rendered")
    }

    /// The card's rect, from a frame with no input.
    fn card_rect(row_edit: Option<RowEdit>) -> egui::Rect {
        render(&[vec![]], row_edit).rect
    }

    fn click_at(p: egui::Pos2) -> Vec<Vec<egui::Event>> {
        let button = |pressed| egui::Event::PointerButton {
            pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
        };
        vec![
            vec![egui::Event::PointerMoved(p)],
            vec![egui::Event::PointerMoved(p)],
            vec![button(true)],
            vec![button(false)],
        ]
    }

    #[test]
    fn a_click_on_a_row_asks_for_that_side() {
        let edit = Some(RowEdit::in_and_out(None));
        let r = card_rect(edit);
        // Mid-row, clear of the in / out pills and the chips.
        let in_row = r.min + egui::vec2(200.0, 50.0);
        let out_row = r.min + egui::vec2(200.0, 82.0);
        assert_eq!(render(&click_at(in_row), edit).row_clicked, Some(PickStage::Input));
        assert_eq!(render(&click_at(out_row), edit).row_clicked, Some(PickStage::Output));
        // The header's own buttons are not a row.
        assert_eq!(render(&click_at(r.min + egui::vec2(150.0, 15.0)), edit).row_clicked, None);
    }

    #[test]
    fn the_grip_is_the_drag_handle_and_not_a_row() {
        let edit = Some(RowEdit::in_and_out(None));
        let r = card_rect(edit);
        let grip = egui::pos2(r.right() - GRIP_DESIGN_W * 0.5, r.center().y + 10.0);
        let res = render(&click_at(grip), edit);
        assert_eq!(res.row_clicked, None);
        let handle = res.drag_handle.expect("reorder is on");
        assert!(handle.rect.contains(grip));
        assert!(handle.rect.width() <= GRIP_DESIGN_W + 0.5, "only the grip drags: {:?}", handle.rect);
    }

    #[test]
    fn a_zone_card_offers_its_output_only() {
        let edit = Some(RowEdit::out_only(None));
        let r = card_rect(edit);
        assert_eq!(render(&click_at(r.min + egui::vec2(200.0, 50.0)), edit).row_clicked, None,
            "a zone's trigger isn't picked");
        assert_eq!(render(&click_at(r.min + egui::vec2(200.0, 82.0)), edit).row_clicked, Some(PickStage::Output));
        // It still reorders by the grip, not the body.
        let res = render(&click_at(r.min + egui::vec2(200.0, 50.0)), edit);
        assert!(res.drag_handle.expect("reorder is on").rect.width() <= GRIP_DESIGN_W + 0.5);
    }

    #[test]
    fn a_one_row_card_asks_for_the_side_its_row_shows() {
        // A Lean card's one row is its outputs.
        let edit = Some(RowEdit::one_row(PickStage::Output, None));
        let r = card_rect(edit);
        assert_eq!(render(&click_at(r.min + egui::vec2(200.0, 50.0)), edit).row_clicked, Some(PickStage::Output));
    }

    #[test]
    fn a_card_without_row_editing_keeps_its_whole_body_as_the_handle() {
        let r = card_rect(None);
        let res = render(&click_at(r.min + egui::vec2(200.0, 50.0)), None);
        assert_eq!(res.row_clicked, None);
        let handle = res.drag_handle.expect("reorder is on");
        assert!(handle.rect.width() > r.width() - 1.0, "{:?}", handle.rect);
    }

    // ── A layer name longer than the card ────────────────────────────────────

    /// A sub-patch layer's Toggle pin, as the app's layer registry names it:
    /// the sub-patch's preset, the layer, and what the pin does.
    const LONG_LAYER_PIN: &str = "layer:aim_toggle";
    const LONG_LAYER: &str = "General purpose with Two-way LS curve v2 › Layer 1 — Toggle";

    /// This frame's layers: one, with no icon — so its chip is a text pill.
    fn one_long_layer() {
        crate::macro_icons::publish_layer_registry(std::sync::Arc::new(vec![
            crate::macro_icons::MacroDisplayEntry {
                pin: LONG_LAYER_PIN.into(),
                name: LONG_LAYER.into(),
                icon: String::new(),
                icon_svg: String::new(),
                signal_type: flexinput_core::SignalType::Bool,
                tint: None,
            },
        ]));
    }

    /// Paint one card `frames` times, the pointer resting at `hover` (screen
    /// points) from the first frame. The frames carry time: egui only shows a
    /// tooltip once the pointer has sat still for its delay.
    fn hover_frames(
        out_pins: &[String],
        row_edit: Option<RowEdit>,
        hover: Option<egui::Pos2>,
        frames: usize,
    ) -> (egui::Rect, Vec<egui::epaint::ClippedShape>) {
        let ctx = egui::Context::default();
        let mut mapping = serde_json::json!({ "in": ["btn_south"], "out": out_pins })
            .as_object().cloned().unwrap();
        let ins = vec!["btn_south".to_string()];
        let mut rect = egui::Rect::NOTHING;
        let mut shapes = Vec::new();
        for frame in 0..frames {
            let mut raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                time: Some(frame as f64 / 60.0),
                ..Default::default()
            };
            if frame == 0 {
                if let Some(p) = hover { raw.events.push(egui::Event::PointerMoved(p)); }
            }
            let out = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    rect = remapper_mapping_card_pixel(
                        ui, NodeId(0), 0, &mut mapping, &ins, Some(out_pins), Skin::Xbox, Skin::Xbox,
                        false, true, true, 0.0, "mappings", false, None, row_edit,
                    ).rect;
                });
            });
            shapes = out.shapes;
        }
        (rect, shapes)
    }

    /// Where a word starting with `starts` was painted, and what it says whole.
    fn painted(shapes: &[egui::epaint::ClippedShape], starts: &str) -> Option<(String, egui::Rect)> {
        shapes.iter().find_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let says: &str = &t.galley.text()[..];
                (says.starts_with(starts))
                    .then(|| (says.to_string(), t.galley.rect.translate(t.pos.to_vec2())))
            }
            _ => None,
        })
    }

    /// Every glyph the frame drew, as one run of words — a tooltip wraps, so a
    /// name is looked for with the spaces and line breaks out of the way.
    fn painted_words(shapes: &[egui::epaint::ClippedShape]) -> String {
        shapes.iter().filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        }).collect::<Vec<_>>().join(" ").replace(char::is_whitespace, "")
    }

    #[test]
    fn a_layer_name_too_long_for_the_card_is_cut_and_said_whole_on_hover() {
        one_long_layer();
        let outs = vec![LONG_LAYER_PIN.to_string()];
        let (rect, shapes) = hover_frames(&outs, None, None, 2);

        // The pill is on the card, cut, and inside its right edge: this is the
        // bug — the whole name used to run off the card's edge.
        let (says, where_) = painted(&shapes, "General purpose").expect("the layer's pill is painted");
        assert!(says.contains('…'), "cut with an ellipsis, not run off: {says}");
        assert!(says.contains("Layer 1"), "its tail — the layer — survives the cut: {says}");
        assert!(where_.right() <= rect.right() + 0.5, "inside the card: {where_:?} vs {:?}", rect);
        assert!(!painted_words(&shapes).contains(&LONG_LAYER.replace(char::is_whitespace, "")),
            "the whole name does not fit the card, so none of it is painted");

        // Hovering the chip says the whole of it.
        let (_rect, shapes) = hover_frames(&outs, None, Some(rect.min + egui::vec2(150.0, 82.0)), 60);
        let words = painted_words(&shapes);
        assert!(words.contains(&LONG_LAYER.replace(char::is_whitespace, "")),
            "the chip's tooltip carries the full name: {words}");
    }

    #[test]
    fn a_picker_row_tells_the_whole_name_of_what_it_sends() {
        one_long_layer();
        let outs = vec![LONG_LAYER_PIN.to_string()];
        let edit = Some(RowEdit::in_and_out(None));
        // The row is one click target, so its band — not the chip — is hovered.
        let (rect, _) = hover_frames(&outs, edit, None, 1);
        let (_rect, shapes) = hover_frames(&outs, edit, Some(rect.min + egui::vec2(150.0, 82.0)), 60);
        let words = painted_words(&shapes);
        assert!(words.contains("Clicktochangetheoutput"), "the row's own tip: {words}");
        assert!(words.contains(&LONG_LAYER.replace(char::is_whitespace, "")),
            "and the row's destination, whole: {words}");
    }
}
