//! Gamepad-nav driving of generic widget fields: the unified multi-field
//! editor, the element/param accessors it edits through, and the cursor
//! hit-testing that maps a pointer position onto a pinned item.

use super::*;

/// The field-focus HUD nav asked for on an Easy body this pass: which field of
/// which element, and the label its pill shows.
#[derive(Clone)]
struct FieldHudReq {
    pass: u64,
    inner: usize,
    element: String,
    idx: usize,
    label: String,
}

fn field_hud_req_id(outer: egui_snarl::NodeId) -> egui::Id {
    egui::Id::new(("gp_nav_field_hud_req", outer.0))
}

/// This pass's HUD request for the Easy body of `outer`, with the focused field's
/// global rect as its renderer last published it, and the pass it did (when the
/// renderer publishes field rects at all).
fn field_hud_req(ctx: &egui::Context, outer: egui_snarl::NodeId) -> Option<(FieldHudReq, Option<(u64, egui::Rect)>)> {
    let pass = ctx.cumulative_pass_nr();
    let req = ctx.data(|d| d.get_temp::<FieldHudReq>(field_hud_req_id(outer)))
        .filter(|r| r.pass == pass)?;
    let field = ctx.data(|d| d.get_temp::<(u64, Vec<egui::Rect>)>(
            egui::Id::new(("gp_nav_field_rects", req.inner, req.element.clone()))))
        .and_then(|(p, frs)| frs.get(req.idx).map(|r| (p, *r)))
        .filter(|(_, r)| r.is_finite() && FlexInputApp::nav_ring_is_worth_drawing(r));
    Some((req, field))
}

/// The focused field's global rect on the Easy body of `outer`, for the body to
/// keep in view. Read after the body has rendered this pass; a rect its renderer
/// has stopped publishing is no guide to where the field is now.
pub(crate) fn nav_field_focus_rect(ctx: &egui::Context, outer: egui_snarl::NodeId) -> Option<egui::Rect> {
    let pass = ctx.cumulative_pass_nr();
    field_hud_req(ctx, outer)
        .and_then(|(_, field)| field)
        .filter(|(p, _)| pass.saturating_sub(*p) <= 2)
        .map(|(_, r)| r)
}

/// Paint the field-focus HUD nav asked for (`nav_publish_field_hud`) on the Easy
/// body of `outer`, after the body has rendered: a ring on the focused field and
/// a pill naming it above `item` (the selected widget's rect), both inside `view`
/// (the part of the screen the body shows). With the widget's top scrolled out
/// of view the pill stays at the top of the view, over the widget, rather than
/// out over the preset bar. `host` is the body's layer: a window over it covers
/// the HUD too.
pub(crate) fn draw_requested_field_hud(
    ctx: &egui::Context,
    outer: egui_snarl::NodeId,
    item: egui::Rect,
    host: egui::LayerId,
    view: egui::Rect,
) {
    let Some((req, field)) = field_hud_req(ctx, outer) else { return; };
    let view = view.intersect(ctx.content_rect());
    let accent = crate::widgets::NavHighlightStyle::of(ctx).accent;
    // Which sub-control is targeted (the pill names it; the ring points at it).
    // Pill only when the renderer hasn't published per-control rects.
    if let Some((_, fr)) = field {
        FlexInputApp::paint_field_glow_ring(ctx, fr, accent, host, view);
    }
    paint_field_label_pill(ctx, egui::Id::new(("gp_nav_field_hud", outer.0)), item, &req.label, accent, host, view);
}

/// The pill naming the focused field (its label and value) just above `item` - the widget,
/// or the part of a whole-module widget it's in - as far as `view` allows. `host` is the
/// layer the widget renders in: a window over it covers the pill too.
pub(crate) fn paint_field_label_pill(
    ctx: &egui::Context,
    id: egui::Id,
    item: egui::Rect,
    label: &str,
    accent: egui::Color32,
    host: egui::LayerId,
    view: egui::Rect,
) {
    if !item.intersect(view).is_positive() {
        return;
    }
    let painter = crate::widgets::nav_highlight_painter(ctx, id, host, view);
    let font = crate::settings::ui_font(12.0);
    let galley = painter.layout_no_wrap(label.to_string(), font.clone(), egui::Color32::WHITE);
    let pad = egui::vec2(6.0, 3.0);
    let size = galley.size() + pad * 2.0;
    // Just above the widget, as far as the view allows.
    let bottom = (item.top() - 6.0 + pad.y).max(view.top() + size.y + 2.0);
    let bg = egui::Rect::from_center_size(
        egui::pos2(item.center().x, bottom - size.y * 0.5), size);
    painter.rect_filled(bg, 4.0, egui::Color32::from_rgba_unmultiplied(20, 20, 24, 230));
    painter.rect_stroke(bg, 4.0, egui::Stroke::new(1.0_f32, accent), egui::StrokeKind::Outside);
    painter.text(bg.center(), egui::Align2::CENTER_CENTER, label, font, egui::Color32::WHITE);
}

/// Ctx-data slot of the focused field's label while the config overlay has the pad:
/// `(nav pass, label)`, for the overlay's viewport to draw (`draw_config_field_glow`).
pub(crate) fn config_field_hud_id() -> egui::Id {
    egui::Id::new("gp_nav_config_field_hud")
}

/// Hand the config overlay's viewport the focused field's label, stamped with this pass.
pub(crate) fn publish_config_field_label(ctx: &egui::Context, label: String) {
    // Read before `data_mut` takes the context: asking for it inside deadlocked the app the
    // moment a field was edited on the overlay.
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(config_field_hud_id(), (pass, label)));
}

impl FlexInputApp {

    /// Unified multi-field editor. Left/right move the focused field; up/down +
    /// stick-X edit the focused field (Value = nudge, Enum/EnumPair = cycle,
    /// Toggle = on South or up/down). West=fine, North=reset focused field.
    /// Publishes the focus index + a small HUD label so the user sees what's
    /// targeted (since the underlying body rows aren't gamepad-aware).
    pub(crate) fn nav_drive_fields(
        &mut self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
        nav: &crate::gamepad_nav::NavInput,
        dt: f32,
        step_dir: Option<crate::gamepad_nav::NavDir>,
        rt_rising: bool,
        lt_rising: bool,
        mag: f32,
    ) {
        use crate::gamepad_nav::NavDir;
        // A pinned JSM editor is two panes sharing one dpad: the faders, and the
        // config text walked a token at a time. LB/RB switch between them, and
        // the text pane has its own driver from here on.
        if self.nav_is_jsm_editor(outer_id) {
            // The command list, while it is open, owns the pad. It is a panel
            // drawn over the editor, so the bumpers, the triggers and the face
            // buttons all belong to it until it closes — otherwise you would be
            // editing a line hidden behind the thing you are reading.
            if self.nav_drive_jsm_list(ctx, outer_id, nav, step_dir, rt_rising, lt_rising) {
                return;
            }
            // The calibration panel owns the pad once it is open, for the same
            // reason the list does: its controls are drawn over the faders, and
            // walking them at the same time would be editing something you can't
            // see. South on the focused row is what opens it.
            if self.nav_drive_jsm_calibrate(ctx, outer_id, nav, rt_rising) {
                return;
            }
            if self.nav_on_widget_part(outer_id) {
                // A JSM module pinned whole has its faders as stops of their own, walked onto
                // straight from the editor: there the editor is the text alone, and the
                // bumpers don't switch it to a second copy of the faders.
                self.gamepad_nav.jsm_pane = crate::gamepad_nav::JsmPane::Text;
            } else if nav.is_rising("btn_lb") || nav.is_rising("btn_rb") {
                self.gamepad_nav.jsm_pane = self.gamepad_nav.jsm_pane.other();
            }
            // LT/RT walk the editor's own config tabs. They are free here: in
            // this widget RT confirms nothing and LT's usual "back out" is
            // covered by East, which is the button people reach for anyway.
            let tab_step = (rt_rising as i32) - (lt_rising as i32);
            if tab_step != 0 {
                self.nav_cycle_jsm_tab(outer_id, tab_step);
            }
            if let Some(inner) = self.nav_selected_inner_node(outer_id) {
                crate::canvas::viewer::publish_jsm_pane(
                    ctx, inner, self.gamepad_nav.jsm_pane.label(),
                );
            }
            if self.gamepad_nav.jsm_pane == crate::gamepad_nav::JsmPane::Text {
                self.nav_drive_jsm_text(ctx, outer_id, nav, step_dir);
                return;
            }
            // Select on the focused fader splits or joins its pair: taken before this, by
            // `nav_jsm_pair_select`, for every place a JSM fader is focused.
        }
        let fields = self.nav_element_fields(outer_id);
        if fields.is_empty() { return; }
        let n = fields.len();
        self.gamepad_nav.field_index = self.gamepad_nav.field_index.min(n - 1);

        // West → fine. North → reset focused field.
        if nav.is_rising("btn_west") {
            self.gamepad_nav.fine_increment = !self.gamepad_nav.fine_increment;
        }
        let fine = self.gamepad_nav.fine_increment;

        // Which axis walks the fields follows how they are actually laid out. Most
        // pinned elements are one ROW of controls, so left/right walks and up/down
        // edits. A JSM editor is one COLUMN of faders, where that would have you
        // pressing left to move down — so there the axes swap. For single-field
        // elements either axis edits, since there is no focus to move.
        let column = self.nav_fields_are_a_column(outer_id);
        // When the focused setting hands the left stick to the game, that stick
        // can't walk the list either — pushing it would aim AND change which
        // setting you were about to adjust. The dpad still walks.
        let lstick_is_the_games = match &fields[self.gamepad_nav.field_index].field {
            NavField::JsmValue { name } => self.nav_tuning_takes_lstick(outer_id, name),
            _ => false,
        };
        let from_dpad = ["dpad_up", "dpad_down", "dpad_left", "dpad_right"]
            .iter()
            .any(|p| nav.is_rising(p));
        let multi = n > 1;
        // Back at neutral, the left stick may edit again (see `stick_walk_latch`).
        if nav.lstick.length() < Self::NAV_STICK_NEUTRAL {
            self.gamepad_nav.stick_walk_latch = false;
        }
        let mut edit_press = 0i32; // -1/+1 from the dpad or the stick
        if let Some(dir) = step_dir {
            // Walking is the destructive one: slipping onto the next setting and
            // then editing THAT is the failure worth preventing, so a stick held
            // near a diagonal doesn't count as a step along the walking axis.
            let walk = |v: NavDir| matches!(
                (column, v),
                (true, NavDir::Up) | (true, NavDir::Down)
                    | (false, NavDir::Left) | (false, NavDir::Right)
            );
            let clear = Self::nav_axis_is_clear(nav.lstick, column)
                && (from_dpad || !lstick_is_the_games);
            match dir {
                d if multi && walk(d) && clear => {
                    let back = matches!(d, NavDir::Up | NavDir::Left);
                    self.gamepad_nav.field_index = if back {
                        self.gamepad_nav.field_index.saturating_sub(1)
                    } else {
                        (self.gamepad_nav.field_index + 1).min(n - 1)
                    };
                    if !from_dpad {
                        self.gamepad_nav.stick_walk_latch = true;
                    }
                }
                // A walking direction that wasn't clear enough is dropped, not
                // turned into an edit — the pad was pointed between the two.
                d if multi && walk(d) => {}
                NavDir::Up | NavDir::Right => edit_press = 1,
                NavDir::Down | NavDir::Left => edit_press = -1,
            }
            // A stick that has been walking doesn't turn into an edit by swerving
            // sideways on the way: it has to come back to neutral first.
            if !from_dpad && self.gamepad_nav.stick_walk_latch {
                edit_press = 0;
            }
        }
        let lstick_latched = self.gamepad_nav.stick_walk_latch;
        let idx = self.gamepad_nav.field_index;
        let def = fields[idx].clone();
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return; };
        // Tell the body which field has focus. The rects come the other way; this
        // is what lets a strip that scrolls bring the focused row into view, so a
        // selection can't sit below the fold with only a highlight ring — drawn
        // over the container, not inside it — to say where it went.
        if let Some((_, element)) = self.nav_selected_element(outer_id) {
            crate::canvas::viewer::publish_nav_focus_field(ctx, inner, &element, idx);
        }

        // North → reset focused field.
        if nav.is_rising("btn_north") {
            match &def.field {
                NavField::Value { key, default, .. } => {
                    let before = self.get_subpatch_param_f32(outer_id, inner, key).unwrap_or(*default);
                    self.set_subpatch_param_f32(outer_id, inner, key, *default);
                    self.nav_follow_curve_scale(outer_id, inner, key, before);
                }
                NavField::Enum { key, opts } =>
                    self.set_subpatch_param_str(outer_id, inner, key, opts[0]),
                NavField::Toggle { key } =>
                    self.set_subpatch_param_bool(outer_id, inner, key, false),
                NavField::EnumPair { key_a, key_b, opts } => {
                    self.set_subpatch_param_str(outer_id, inner, key_a, opts[0].1);
                    self.set_subpatch_param_str(outer_id, inner, key_b, opts[0].2);
                }
                // Back to the value this setting held before the pad started
                // nudging it. See `GamepadNav::jsm_baseline` for why that, and
                // not JSM's own default.
                NavField::JsmValue { name } => self.nav_restore_jsm_baseline(outer_id, inner, name),
                // Nothing to reset: the row holds no value, and North is the
                // snapshot toggle once the panel it opens owns the pad.
                NavField::JsmCalibrate => {}
            }
        }

        match &def.field {
            NavField::Value { key, lo, hi, default, step } => {
                let press = edit_press as f32;
                let cont = if mag > crate::gamepad_nav::FIELD_STICK_ENGAGE && !lstick_latched {
                    Self::nav_edit_axis(nav.lstick.x)
                } else {
                    0.0
                };
                if press != 0.0 || cont != 0.0 {
                    let before = self.get_subpatch_param_f32(outer_id, inner, key).unwrap_or(*default);
                    self.nav_adjust_field_value(outer_id, inner, *key, *lo, *hi, *default, *step,
                        press, cont, fine, dt);
                    self.nav_follow_grid_link(outer_id, inner, key, before, *hi);
                    self.nav_follow_curve_scale(outer_id, inner, key, before);
                }
            }
            NavField::Enum { key, opts } => {
                // South or up/down cycles; up/right = +1, down/left = -1.
                let dir = if nav.is_rising("btn_south") || rt_rising { 1 } else { edit_press };
                if dir != 0 {
                    let cur = self.get_subpatch_param_str(outer_id, inner, key)
                        .unwrap_or_else(|| opts[0].to_string());
                    let cu = opts.iter().position(|o| *o == cur).unwrap_or(0) as i32;
                    let next = opts[(cu + dir).rem_euclid(opts.len() as i32) as usize];
                    self.set_subpatch_param_str(outer_id, inner, key, next);
                }
            }
            NavField::Toggle { key } => {
                if nav.is_rising("btn_south") || rt_rising || edit_press != 0 {
                    let cur = self.get_subpatch_param_bool(outer_id, inner, key).unwrap_or(false);
                    // up/right → on, down/left → off; South toggles.
                    let next = if nav.is_rising("btn_south") || rt_rising { !cur }
                               else { edit_press > 0 };
                    self.set_subpatch_param_bool(outer_id, inner, key, next);
                }
            }
            NavField::JsmValue { name } => {
                self.nav_note_jsm_baseline(outer_id, name);
                let press = edit_press as f32;
                // The stick this setting hands to the game is not one nav may
                // use — you would be aiming and adjusting with the same thumb —
                // so such a setting is adjusted with the other one.
                let lstick_is_free = !self.nav_tuning_takes_lstick(outer_id, name);
                let stick = if lstick_is_free { nav.lstick } else { nav.rstick };
                // In a column the faders are walked with up/down, so the value is
                // driven by the stick's X — and vice versa, or holding the stick
                // to adjust would also be holding it to change focus. The left
                // stick fresh from walking edits nothing until it has been back
                // to neutral.
                let cont = if stick.length() > crate::gamepad_nav::FIELD_STICK_ENGAGE
                    && !(lstick_is_free && lstick_latched)
                {
                    Self::nav_edit_axis(if column { stick.x } else { stick.y })
                } else {
                    0.0
                };
                if press != 0.0 || cont != 0.0 {
                    // A fraction of the setting's own range, so one rate suits a
                    // 0..1 deadzone and a 0..3600 unwind rate alike.
                    let scale = if fine { 0.25 } else { 1.0 };
                    let delta = (press * 0.02 + cont * 0.6 * dt) * scale;
                    self.nav_adjust_jsm_knob(outer_id, inner, name, delta);
                }
            }
            // Focus only: South opens the panel, and it drives itself from there
            // (`nav_drive_jsm_calibrate`), so there is nothing to adjust here.
            NavField::JsmCalibrate => {}
            NavField::EnumPair { key_a, key_b, opts } => {
                let dir = if nav.is_rising("btn_south") || rt_rising { 1 } else { edit_press };
                if dir != 0 {
                    let a = self.get_subpatch_param_str(outer_id, inner, key_a).unwrap_or_default();
                    let b = self.get_subpatch_param_str(outer_id, inner, key_b).unwrap_or_default();
                    let cu = opts.iter().position(|o| o.1 == a && o.2 == b).unwrap_or(0) as i32;
                    let nx = &opts[(cu + dir).rem_euclid(opts.len() as i32) as usize];
                    self.set_subpatch_param_str(outer_id, inner, key_a, nx.1);
                    self.set_subpatch_param_str(outer_id, inner, key_b, nx.2);
                }
            }
        }

        // Publish a focus HUD near the selected item so the user sees which
        // field is targeted + its label/value.
        self.nav_publish_field_hud(ctx, outer_id, inner, &fields, idx, fine);
    }

    /// Value-field nudge: decade or linear stepping (shared with the standalone
    /// numeric widgets), per-field bounds.
    #[allow(clippy::too_many_arguments)]
    /// A Log/Exp scale set from the pad moves the curve's points with it, every lane's, as
    /// the slider does (`curve_rows::set_curve_scale`): the param on its own left the
    /// points where they were on the graph, which changed what each one stood for - the
    /// curve didn't follow the scale.
    fn nav_follow_curve_scale(&mut self, outer_id: egui_snarl::NodeId, inner: egui_snarl::NodeId, key: &str, before: f32) {
        if key != "scale_t" {
            return;
        }
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id) else { return };
        let Some(node) = sp.get_node_mut(inner) else { return };
        let now = node.params.get("scale_t").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        crate::canvas::viewer::curve_rows::rescale_curve_points(node, before, now);
    }

    /// A curve's grid H / V counts — and its In / Out ranges — are linked unless set apart
    /// (`GRID_UNLINKED`): nudging one from the pad moves the other by as much,
    /// as dragging it does in the body.
    fn nav_follow_grid_link(&mut self, outer_id: egui_snarl::NodeId, inner: egui_snarl::NodeId,
        key: &str, before: f32, hi: f32)
    {
        let is_curve = matches!(self.nav_selected_module_id(outer_id).as_deref(),
            Some("module.response_curve" | "module.vec_response_curve" | "module.twoway_response_curve"));
        if !is_curve { return; }
        // In and Out ranges (and a motion view's): linked unless set apart
        // (`RANGE_UNLINKED`), an end scales its counterpart by the same ratio.
        if let Some(other) = range_counterpart(key) {
            if self.get_subpatch_param_bool(outer_id, inner, crate::canvas::viewer::RANGE_UNLINKED).unwrap_or(false) {
                return;
            }
            // Out reads as a share of a stick's range, so In has nothing to scale it by.
            let canvas = &self.tabs[self.active_tab].canvas;
            if nav_scope(&canvas.snarl, outer_id).and_then(|sp| sp.get_node(inner))
                .is_some_and(|n| n.extra.curve_out_deflects)
            {
                return;
            }
            let after = self.get_subpatch_param_f32(outer_id, inner, key).unwrap_or(before);
            if after == before { return; }
            let Some(o) = self.get_subpatch_param_f32(outer_id, inner, other) else { return };
            // Slot 0 is the nudged end, slot 2 its counterpart.
            let mut now = [after, 0.0, o, 0.0];
            crate::canvas::viewer::follow_range_link([before, 0.0, o, 0.0], &mut now);
            self.set_subpatch_param_f32(outer_id, inner, other, now[2]);
            return;
        }
        let other = match key { "grid_x" => "grid_y", "grid_y" => "grid_x", _ => return };
        if self.get_subpatch_param_bool(outer_id, inner, crate::canvas::viewer::GRID_UNLINKED).unwrap_or(false) {
            return;
        }
        let after = self.get_subpatch_param_f32(outer_id, inner, key).unwrap_or(before);
        let d = (after - before).round();
        if d == 0.0 { return; }
        let o = self.get_subpatch_param_f32(outer_id, inner, other).unwrap_or(4.0);
        self.set_subpatch_param_i64(outer_id, inner, other, (o + d).clamp(1.0, hi) as i64);
    }

    pub(crate) fn nav_adjust_field_value(&mut self, outer_id: egui_snarl::NodeId, inner: egui_snarl::NodeId,
        key: &str, lo: f32, hi: f32, default: f32, step: NavStep,
        press: f32, cont: f32, fine: bool, dt: f32)
    {
        // A display-scaled field is nudged entirely in display units (steps +
        // grid snap), then written back in param units.
        let (factor, step) = match step {
            NavStep::FixedScaled { coarse, factor } => (factor.max(f32::EPSILON), NavStep::Fixed(coarse)),
            s => (1.0, s),
        };
        let cur = self.get_subpatch_param_f32(outer_id, inner, key).unwrap_or(default) * factor;
        let (lo, hi) = (lo * factor, hi * factor);
        let press_step = match step {
            NavStep::Decade => {
                let v = (cur - lo).abs().max(1e-6);
                let decade = 10f32.powf(v.log10().floor()).max(1.0);
                let coarse = if decade <= 1.0 { 1.0 } else { decade * 0.5 };
                if fine { coarse * 0.1 } else { coarse }
            }
            NavStep::Linear => {
                let span = (hi - lo).abs().max(f32::EPSILON);
                span * if fine { 0.005 } else { 0.02 }
            }
            NavStep::Fixed(coarse) | NavStep::FixedScaled { coarse, .. } => {
                if fine { coarse * 0.1 } else { coarse }
            }
        };
        let accel = self.settings.cursor_accel.max(1.0);
        let cont_curved = cont.signum() * cont.abs().clamp(0.0, 1.0).powf(accel);
        let cont_per_s = press_step * if fine { 8.0 } else { 25.0 };
        let mut delta = 0.0f32;
        if press != 0.0 { delta += press * press_step; }
        if cont != 0.0  { delta += cont_curved * cont_per_s * dt; }
        if delta == 0.0 { return; }
        // Whole-unit params read better rounded — but a small linear step (e.g.
        // grid 1..20 → step ~0.38) rounds back to the current value and looks
        // dead. For those, a discrete dpad/stick press must move at least one
        // whole unit in the press direction.
        let whole = matches!(key, "grid_x" | "grid_y" | "trail_ms");
        let mut next = (cur + delta).clamp(lo, hi);

        // Fixed-step fields SNAP onto their step grid on a discrete dpad press,
        // so a value lands cleanly (RWS → 5.0, 6.0; fine → 5.1; FOV → whole
        // degrees) instead of drifting to 4.999 as a span-scaled linear step
        // would. Continuous stick adjustment stays smooth, and the mouse
        // DragValue still accepts any typed value for edge cases.
        if press != 0.0 {
            if let NavStep::Fixed(_) = step {
                let s = press_step.max(1e-6);
                let idx = cur / s;
                let on_grid = (idx.round() * s - cur).abs() < s * 0.25;
                let target = if on_grid {
                    idx.round() + press.signum()
                } else if press > 0.0 {
                    idx.ceil()
                } else {
                    idx.floor()
                };
                // Round to the step's own precision to shed float fuzz.
                let m = if s >= 1.0 { 1.0 } else { 10f32.powf((-s.log10()).ceil().max(0.0)) };
                next = (((target * s) * m).round() / m).clamp(lo, hi);
            }
        }
        if whole {
            next = next.round();
            if press != 0.0 && (next - cur.round()).abs() < 0.5 {
                next = (cur.round() + press.signum()).clamp(lo, hi);
            }
            // These renderers read the param with `as_i64()` and ignore a JSON
            // float, so whole-unit params MUST be stored as integers.
            self.set_subpatch_param_i64(outer_id, inner, key, next as i64);
            return;
        }
        self.set_subpatch_param_f32(outer_id, inner, key, next / factor);
    }

    /// Outward-bloom ring on a focused sub-control's rect, drawn on the given
    /// context's Foreground layer and kept inside `clip`. Shared by the Easy body
    /// (`draw_requested_field_hud`) and the config overlay
    /// (`config_draw_field_glow`) so the value-field glow shows in BOTH viewports
    /// — the overlay is a separate window, so nav's own root-viewport draw never
    /// reaches it. No-op on a degenerate rect. `host` is the layer the field's
    /// body renders in.
    pub(crate) fn paint_field_glow_ring(ctx: &egui::Context, fr: egui::Rect, accent: egui::Color32,
        host: egui::LayerId, clip: egui::Rect)
    {
        if !fr.is_finite() || fr.width() <= 0.5 { return; }
        let p = crate::widgets::nav_highlight_painter(
            ctx, egui::Id::new("gp_nav_field_glow"), host, clip);
        crate::widgets::paint_nav_bloom(&p, fr, accent, 5.0, 150.0, 7.0, 6, 2.0, 1.5, 2.0);
    }

    /// Ask for the multi-field focus HUD on the Easy body: a ring on the focused
    /// field and a label pill naming it and its value. The body paints both once
    /// it has rendered (`draw_requested_field_hud`), from the rects it publishes
    /// this pass: painted here, before the body, they sat a frame behind every
    /// scroll and over whatever the body had scrolled them under.
    pub(crate) fn nav_publish_field_hud(&self, ctx: &egui::Context, outer_id: egui_snarl::NodeId,
        inner: egui_snarl::NodeId, fields: &[NavFieldDef], idx: usize, fine: bool)
    {
        let def = &fields[idx];
        // Read the focused field's current value as a string for the HUD.
        let val_str = match &def.field {
            NavField::Value { key, step, .. } =>
                self.get_subpatch_param_f32(outer_id, inner, key)
                    .map(|v| match step {
                        // Display-scaled fields are large whole-unit readings.
                        NavStep::FixedScaled { factor, .. } => format!("{:.0}", v * factor),
                        _ => format!("{:.3}", v),
                    })
                    .unwrap_or_default(),
            NavField::Enum { key, .. } | NavField::EnumPair { key_a: key, .. } =>
                self.get_subpatch_param_str(outer_id, inner, key).unwrap_or_default(),
            NavField::Toggle { key } =>
                if self.get_subpatch_param_bool(outer_id, inner, key).unwrap_or(false) { "ON".into() } else { "OFF".into() },
            NavField::JsmValue { name } => self
                .nav_jsm_knobs(outer_id)
                .into_iter()
                .find(|k| k.key() == *name)
                .map(|k| if k.integral {
                    format!("{}", k.value.round() as i64)
                } else {
                    format!("{:.2}", k.value)
                })
                .unwrap_or_default(),
            // What the row would do if South were pressed: the method waiting to
            // run, or how far the sweep already running has got.
            NavField::JsmCalibrate => self.nav_jsm_cal_summary(outer_id),
        };
        let n = fields.len();
        let label = if n > 1 {
            format!("[{}/{}] {} = {}{}", idx + 1, n, def.label, val_str,
                if fine { "  (fine)" } else { "" })
        } else {
            format!("{} = {}{}", def.label, val_str, if fine { "  (fine)" } else { "" })
        };
        // While the config overlay is up it draws its OWN field glow + label in its
        // viewport (`draw_config_field_glow`); drawing here too would double the
        // ring as a ghost on the main window when it sits in front of the overlay.
        if crate::config_overlay::config_overlay_visible(ctx) {
            publish_config_field_label(ctx, label);
            return;
        }
        // The field's rects are keyed by (inner, element): a single inner node
        // exposes several element rows, each rendered separately.
        let element = self.nav_selected_element(outer_id)
            .map(|(_, e)| e).unwrap_or_default();
        let req = FieldHudReq { pass: ctx.cumulative_pass_nr(), inner: inner.0, element, idx, label };
        ctx.data_mut(|d| d.insert_temp(field_hud_req_id(outer_id), req));
    }

    /// Read/write a String param on an inner sub-patch node.
    pub(crate) fn get_subpatch_param_str(&self, outer_id: egui_snarl::NodeId,
        inner: egui_snarl::NodeId, key: &str) -> Option<String>
    {
        let canvas = &self.tabs[self.active_tab].canvas;
        let sp = nav_scope(&canvas.snarl, outer_id)?;
        sp.get_node(inner)?.params.get(key)?.as_str().map(|s| s.to_string())
    }
    pub(crate) fn set_subpatch_param_str(&mut self, outer_id: egui_snarl::NodeId,
        inner: egui_snarl::NodeId, key: &str, val: &str)
    {
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id) else { return; };
        if let Some(node) = sp.get_node_mut(inner) {
            node.params.insert(key.to_string(), serde_json::Value::String(val.to_string()));
        }
    }
    pub(crate) fn set_subpatch_param_bool(&mut self, outer_id: egui_snarl::NodeId,
        inner: egui_snarl::NodeId, key: &str, val: bool)
    {
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id) else { return; };
        if let Some(node) = sp.get_node_mut(inner) {
            node.params.insert(key.to_string(), serde_json::Value::Bool(val));
        }
    }
    pub(crate) fn get_subpatch_param_bool(&self, outer_id: egui_snarl::NodeId,
        inner: egui_snarl::NodeId, key: &str) -> Option<bool>
    {
        let canvas = &self.tabs[self.active_tab].canvas;
        let sp = nav_scope(&canvas.snarl, outer_id)?;
        sp.get_node(inner)?.params.get(key)?.as_bool()
    }

    /// True if sub-patch item `idx` is a gamepad-editable widget (knob/constant/
    /// dropdown/switch/curve/remapper), not a decorative element. Only the
    /// `"curve"` element of a response curve is selectable (its scale/range/grid
    /// rows are separate, non-dot elements).
    pub(crate) fn sp_item_is_editable(
        sp: &crate::canvas::node::UiSubPatch,
        idx: usize,
    ) -> bool {
        use crate::canvas::node::LayoutItem;
        let Some(LayoutItem::Module(m)) = sp.items.get(idx) else { return false; };
        // On another tab of the layout than the one showing: not there to reach.
        if !sp.items[idx].on_tab(sp.active_tab, sp.layout_tabs.len()) {
            return false;
        }
        let inner = egui_snarl::NodeId(m.inner_node_id);
        let Some(mid) = sp.snarl.get_node(inner)
            .map(|n| crate::canvas::viewer::curve_ui_module_id(n).to_string()) else { return false; };
        Self::pin_is_nav_target(&mid, &m.element_id)
    }

    /// Whether a pin of `elem` of a `mid` module is one the pad stops on: a widget it has a
    /// handler for, or a module pinned whole with parts to work in. The Easy body and the
    /// config overlay walk the same pins.
    pub(crate) fn pin_is_nav_target(mid: &str, elem: &str) -> bool {
        Self::elem_is_nav_target(mid, elem) || (elem == "whole_module" && Self::module_widget_navigable(mid))
    }

    /// Whether a module pinned whole has parts the pad can work in: everything but what only
    /// shows - the scopes and readouts, a note, a picture.
    pub(crate) fn module_widget_navigable(mid: &str) -> bool {
        !mid.starts_with("display.") && !matches!(mid, "module.label" | "module.svg")
    }

    /// The stops of a module pinned whole (`mid`, pinned as `elem`, its node `inner`) as its
    /// widget drew it in `viewport` last pass, on the screen: each field of each row the pad
    /// works in, one by one, and each other part whole - a graph, a nested editor (the JSM
    /// editor keeps the pad to itself once entered), a row whose fields aren't known. `None`
    /// unless the pin is a module pinned whole the pad walks into: one with a walk of its own
    /// (the mapping modules' card views) is a single stop, entered as before.
    pub(crate) fn nav_widget_stops(
        ctx: &egui::Context,
        mid: &str,
        elem: &str,
        inner: usize,
        viewport: egui::ViewportId,
    ) -> Option<Vec<WidgetStop>> {
        if elem != "whole_module" || Self::elem_is_nav_target(mid, elem) || !Self::module_widget_navigable(mid) {
            return None;
        }
        // Stamped with the nav pass, so a widget on the config overlay - a viewport of its own,
        // counting its own passes - answers too.
        let (pass, parts): (u64, Vec<crate::canvas::viewer::ModulePart>) =
            ctx.data(|d| d.get_temp(crate::canvas::viewer::module_parts_id(inner, viewport)))?;
        if pass + 2 < crate::widgets::nav_pass(ctx) {
            return None;
        }
        let mut stops = Vec::new();
        for part in parts {
            if !Self::elem_is_nav_target(mid, &part.element) {
                continue;
            }
            let field_row = Self::elem_has_fields(mid, &part.element) && !(mid == "module.jsm" && part.element == "editor");
            let fields: Vec<(usize, egui::Rect)> = part.fields.iter().copied().enumerate()
                .filter(|(_, r)| field_row && r.is_finite() && r.is_positive())
                .collect();
            // A row whose every field is greyed out (published, none drawn live) is passed by.
            if field_row && fields.is_empty() && !part.fields.is_empty() {
                continue;
            }
            if fields.is_empty() {
                stops.push((part.element, None, part.rect));
            } else {
                stops.extend(fields.into_iter().map(|(k, r)| (part.element.clone(), Some(k), r)));
            }
        }
        (!stops.is_empty()).then_some(stops)
    }

    /// The stops of the Easy body's walk, on the screen: each widget the pad stops on - and for
    /// a module pinned whole, its own stops instead (`nav_widget_stops`) - as `(item, part,
    /// field, rect)`.
    pub(crate) fn nav_easy_stops(&self, ctx: &egui::Context, outer_id: egui_snarl::NodeId) -> Vec<EasyStop> {
        let rects: Option<(u64, Vec<(usize, egui::Rect)>)> =
            ctx.data(|d| d.get_temp(egui::Id::new(("gp_nav_item_rects", outer_id.0))));
        let Some((_, rects)) = rects else { return Vec::new() };
        let canvas = &self.tabs[self.active_tab].canvas;
        let Some(sp) = canvas.snarl.get_node(outer_id).and_then(|n| n.subpatch.as_ref()) else { return Vec::new() };
        let mut out = Vec::new();
        for (i, r) in rects {
            if !Self::sp_item_is_editable(sp, i) {
                continue;
            }
            let inner = match sp.items.get(i) {
                Some(crate::canvas::node::LayoutItem::Module(m)) => m.inner_node_id,
                _ => continue,
            };
            let stops = sp_item_element(sp, i)
                .and_then(|(mid, elem)| Self::nav_widget_stops(ctx, &mid, &elem, inner, egui::ViewportId::ROOT));
            match stops {
                Some(stops) => out.extend(stops.into_iter().map(|(p, f, r)| (i, Some(p), f, r))),
                None => out.push((i, None, None, r)),
            }
        }
        out
    }

    /// Which of `stops` the Easy body's walk is on: its selection, and on a module pinned
    /// whole its stop there - or the first of that item's, where its stop is gone.
    pub(crate) fn nav_easy_stop_at(&self, outer_id: egui_snarl::NodeId, stops: &[EasyStop]) -> Option<usize> {
        let canvas = &self.tabs[self.active_tab].canvas;
        let sel = canvas.snarl.get_node(outer_id)?.subpatch.as_ref()?.selected_item?;
        let (part, field) = if self.gamepad_nav.module_part_item == Some(sel) {
            (self.gamepad_nav.module_part.clone(), self.gamepad_nav.module_field)
        } else {
            (None, None)
        };
        stops.iter().position(|s| s.0 == sel && s.1 == part && s.2 == field)
            .or_else(|| stops.iter().position(|s| s.0 == sel))
    }

    /// Put the Easy body's walk on `stop`: its item selected, and on a module pinned whole its
    /// part and field.
    pub(crate) fn nav_select_easy_stop(&mut self, outer_id: egui_snarl::NodeId, stop: &EasyStop) {
        let canvas = &mut self.tabs[self.active_tab].canvas;
        if let Some(sp) = canvas.snarl.get_node_mut(outer_id).and_then(|n| n.subpatch.as_mut()) {
            sp.selected_item = Some(stop.0);
            sp.selected_items = vec![stop.0];
        }
        self.gamepad_nav.module_part = stop.1.clone();
        self.gamepad_nav.module_field = stop.2;
        self.gamepad_nav.module_part_item = stop.1.as_ref().map(|_| stop.0);
    }

    /// The stop of the Easy body's walk under the RS / gyro cursor: the smallest one it's in.
    pub(crate) fn nav_cursor_hit_stop(&self, ctx: &egui::Context, outer_id: egui_snarl::NodeId) -> Option<EasyStop> {
        let cursor = self.gamepad_nav.cursor_pos;
        self.nav_easy_stops(ctx, outer_id)
            .into_iter()
            .filter(|s| s.3.contains(cursor))
            .min_by(|a, b| a.3.area().total_cmp(&b.3.area()))
    }

    /// On a section heading of a module pinned whole (the walk stopped on it): fold or unfold
    /// the section, as a click on it does. `false` when the walk isn't on one.
    pub(crate) fn nav_flip_section_fold(&mut self, ctx: &egui::Context, outer_id: egui_snarl::NodeId) -> bool {
        let Some((_, part)) = self.nav_selected_element(outer_id) else { return false };
        let Some(key) = part.strip_prefix(crate::canvas::viewer::WIDGET_FOLD_PREFIX) else { return false };
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return false };
        let open: Option<bool> = ctx.data(|d| d.get_temp(crate::canvas::viewer::section_open_id(inner.0, key)));
        let Some(open) = open else { return false };
        let base = self.tabs[self.active_tab].canvas.snapshot_for_undo();
        // The section's param says whether it's folded: an open one folds.
        self.set_subpatch_param_bool(outer_id, inner, &format!("fold_{key}"), open);
        let canvas = &mut self.tabs[self.active_tab].canvas;
        canvas.commit_undo_if_changed(base);
        canvas.mutation_gen = canvas.mutation_gen.wrapping_add(1);
        ctx.request_repaint();
        true
    }

    /// Flip the Toggle field `k` of the selected element - the walk stopped on it in a module
    /// pinned whole, where South flips it straight away rather than entering the row. `false`
    /// when that field isn't a Toggle.
    pub(crate) fn nav_flip_toggle_field(&mut self, outer_id: egui_snarl::NodeId, k: usize) -> bool {
        let fields = self.nav_element_fields(outer_id);
        let Some(NavFieldDef { field: NavField::Toggle { key }, .. }) = fields.get(k) else { return false };
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return false };
        let base = self.tabs[self.active_tab].canvas.snapshot_for_undo();
        let cur = self.get_subpatch_param_bool(outer_id, inner, key).unwrap_or(false);
        self.set_subpatch_param_bool(outer_id, inner, key, !cur);
        self.tabs[self.active_tab].canvas.commit_undo_if_changed(base);
        true
    }

    /// Pure (module, element) test for "the cursor can target this and the nav
    /// driver has a handler for it". Single source of truth shared by the cursor
    /// hit-test and any other place that needs targetability without selection
    /// context. Mirrors the arms of `nav_selected_kind`.
    pub(crate) fn elem_is_nav_target(mid: &str, elem: &str) -> bool {
        match (mid, elem) {
            // A section heading in a module pinned whole: South folds or unfolds it.
            (_, e) if e.starts_with(crate::canvas::viewer::WIDGET_FOLD_PREFIX) => true,
            // Single-actuation widgets.
            ("module.knob", _) | ("module.constant", _)
            | ("module.dropdown", _) | ("module.switch", _) => true,
            // Curves: the dot graph plus every editable option row.
            ("module.response_curve", "curve")
            | ("module.vec_response_curve", "curve")
            | ("module.vec_reshape", "curve")
            | ("module.twoway_response_curve", "curve")
            // Envelope's ADSR graph shares the dot-editing path (+ a sustain line).
            | ("generator.envelope", "curve") => true,
            // ASTH scope's EQ is dot-editable via the shared curve-dot path.
            ("module.audio_stream_haptics", "asth_scope") => true,
            // Remapper-family mapping widgets (filter cycle + in-body capture).
            ("module.remapper", _) | ("module.map_action", _)
            | ("module.automap_combiner", _) => true,
            // Touch Zones AND Virtual Menu: "field" = grid/ring line editing,
            // "cards" = the zone-tab mapping list. The menu reuses TZ's storage
            // (col_edges/row_edges/tree/zone_maps), so both drive the same nav.
            // MUST mirror the corresponding arms in `nav_selected_kind`.
            ("module.touch_zones", "field") | ("module.touch_zones", "cards")
            | ("module.menu", "field") | ("module.menu", "cards") => true,
            // Area Mapper: the field drives the same line-editing levels with its
            // own geometry (`nav_drive_area_field`); the cards are TZ cards.
            ("module.area_mapper", "field") | ("module.area_mapper", "cards") => true,
            ("processing.gyro_3dof", "lean_left")
            | ("processing.gyro_3dof", "lean_right") => true,
            // Real World Calibration: one button, pressed with South (handled before the
            // editors in `nav_drive_config_overlay`). It has no fields, so without this arm
            // the pad walked straight past the one widget that needs the pad.
            ("processing.rws", crate::rws_cal::ELEMENT) | ("module.jsm", crate::rws_cal::ELEMENT) => true,
            // JSM Config: a pinned setting's fader is driven like a Knob. The
            // editor and the curve are not targets — there is nothing on either
            // a pad can usefully do, and a target you cannot act on just makes
            // the overlay harder to get through.
            // A fader pinned on its own is a Value widget; the whole editor is a
            // multi-field one you step through. The curve is neither — nothing a
            // pad can do there.
            ("module.jsm", e) => crate::canvas::viewer::jsm_knob_name_of(e).is_some()
                || e == "editor",
            // Everything else is a field row — targetable iff it has fields.
            _ => Self::elem_has_fields(mid, elem),
        }
    }

    /// Static mirror of `nav_element_fields`' coverage (pure (module, element)
    /// test) — used by the cursor hit-test, which has no selection context.
    /// MUST stay in sync with `nav_element_fields`.
    pub(crate) fn elem_has_fields(mid: &str, elem: &str) -> bool {
        matches!(
            (mid, elem),
            ("module.jsm", "editor")
            | ("module.delay", "ms")
            | ("module.average", "samples") | ("module.average", "spike_mad")
            | ("module.dc_filter", "window_ms") | ("module.dc_filter", "decay_ms")
            | ("logic.delay", "time") | ("logic.delay", "mode")
            | ("logic.has_changed", "hysteresis")
            | ("module.sample_hold", "mode")
            | ("generator.oscillator", "freq") | ("generator.oscillator", "phase")
            | ("generator.oscillator", "shape")
            | ("processing.gyro_3dof", "lean_threshold")
            | ("processing.gyro_3dof", "pointer_mode") | ("processing.gyro_3dof", "mode")
            | ("processing.gyro_3dof", "steering_mode")
            | ("processing.gyro_3dof", "steering_opts")
            | ("processing.gyro_3dof", "roll_mix") | ("processing.gyro_3dof", "hold_offset")
            | ("processing.gyro_3dof", "edge_turn") | ("processing.gyro_3dof", "orient_source")
            | ("processing.gyro_3dof", "orient_scale") | ("processing.gyro_3dof", "orient_drift")
            | ("processing.gyro_3dof", "orient_recenter")
            | ("processing.gyro_3dof", "gyro_invert") | ("processing.gyro_3dof", "accel_invert")
            | ("logic.counter", "mode") | ("logic.counter", "range_mode")
            | ("logic.counter", "step") | ("logic.counter", "min_max")
            | ("module.selector", "mode") | ("module.selector", "range_mode")
            | ("module.selector", "step") | ("module.selector", "min_max")
            | ("module.response_curve", "scale_row") | ("module.response_curve", "range_row")
            | ("module.response_curve", "grid_row") | ("module.response_curve", "grid_options_row")
            | ("module.vec_response_curve", "scale_row") | ("module.vec_response_curve", "range_row")
            | ("module.vec_response_curve", "grid_row") | ("module.vec_response_curve", "grid_options_row")
            | ("module.vec_reshape", "target_row") | ("module.vec_reshape", "options_row")
            | ("module.vec_reshape", "range_row") | ("module.vec_reshape", "grid_row")
            | ("module.vec_reshape", "preset_row")
            | ("module.twoway_response_curve", "scale_row") | ("module.twoway_response_curve", "range_row")
            | ("module.twoway_response_curve", "grid_row") | ("module.twoway_response_curve", "grid_options_row")
            | ("module.twoway_response_curve", "hyst_row") | ("module.twoway_response_curve", "interp_row")
            | ("module.twoway_response_curve", "lane_toggle")
            | ("generator.envelope", "time_row") | ("generator.envelope", "sustain_row")
            | ("generator.envelope", "mode_row") | ("generator.envelope", "grid_row")
            | ("generator.envelope", "grid_options_row")
            | ("display.oscilloscope", "controls")
            | ("display.oscilloscope", "grid_row")
            | ("display.trigscope", "controls")
            | ("display.trigscope", "grid_row")
            | ("module.audio_stream_haptics", "asth_mode_row")
            | ("module.audio_stream_haptics", "asth_volume")
            | ("module.audio_stream_haptics", "asth_release")
            | ("module.audio_stream_haptics", "asth_crossover")
            | ("module.audio_stream_haptics", "asth_amplitude")
            | ("module.audio_stream_haptics", "asth_balance")
            | ("module.audio_stream_haptics", "asth_swap_row")
            | ("module.audio_stream_haptics", "asth_bands_row")
            | ("module.audio_stream_haptics", "asth_pads_row")
            | ("module.audio_stream_haptics", "asth_rumble_mix")
            | ("module.menu", "options")
            | ("module.area_mapper", "options") | ("module.area_mapper", "border")
            | ("module.area_mapper", "layers") | ("module.area_mapper", "press")
            | ("module.area_mapper", "analog")
            | ("processing.rws", "scale") | ("processing.rws", "rws")
            | ("processing.rws", "stick_dps") | ("processing.rws", "gyro_scale") | ("processing.rws", "vh")
            | ("processing.rws", "measure")
            | ("processing.rws", "field") | ("processing.rws", "style")
            | ("processing.rws", "flick") | ("processing.rws", "suppress")
            | ("processing.rws", "flick_opts") | ("processing.rws", "flick_speed")
            | ("processing.rws", "flick_zone") | ("processing.rws", "flick_aim")
            | ("processing.rws", "flick_feel") | ("processing.rws", "flick_route")
            | ("processing.rws", "flick_view")
            | ("module.stick_rotation", "options") | ("module.stick_rotation", "sens")
            | ("module.stick_rotation", "deadzone") | ("module.stick_rotation", "stabilise")
            | ("module.stick_rotation", "hold") | ("module.stick_rotation", "takeover")
            | ("module.stick_rotation", "field")
            | ("math.negate", "unipolar")
            | ("math.quantize", "factor") | ("math.quantize", "mode")
            | ("module.vec_to_deflection", "angle_unit")
        )
    }

    /// Read an f32 param on an active-tab node (top-level snarl).
    pub(crate) fn get_node_param_f32(&self, node: egui_snarl::NodeId, key: &str) -> Option<f32> {
        let canvas = &self.tabs[self.active_tab].canvas;
        canvas.snarl.get_node(node)?.params.get(key)?.as_f64().map(|v| v as f32)
    }
    /// Write an f32 param on an active-tab node (top-level snarl).
    pub(crate) fn set_node_param_f32(&mut self, node: egui_snarl::NodeId, key: &str, val: f32) {
        let canvas = &mut self.tabs[self.active_tab].canvas;
        if let Some(n) = canvas.snarl.get_node_mut(node) {
            // A gamepad card's Deadzone is both sticks' (the Calibration
            // window can set the right stick apart).
            if n.module_id == "device.source" && key == "deadzone" {
                crate::canvas::viewer::set_both_stick_deadzones(&mut n.params, val);
                return;
            }
            n.params.insert(key.to_string(), serde_json::Value::from(val as f64));
        }
    }
    pub(crate) fn get_node_param_bool(&self, node: egui_snarl::NodeId, key: &str) -> Option<bool> {
        let canvas = &self.tabs[self.active_tab].canvas;
        canvas.snarl.get_node(node)?.params.get(key)?.as_bool()
    }
    pub(crate) fn set_node_param_bool(&mut self, node: egui_snarl::NodeId, key: &str, val: bool) {
        let canvas = &mut self.tabs[self.active_tab].canvas;
        if let Some(n) = canvas.snarl.get_node_mut(node) {
            n.params.insert(key.to_string(), serde_json::Value::Bool(val));
        }
    }

    /// Config-overlay nav override (M3.6): when the config overlay is editing a
    /// tweak-pin, the shared nav resolvers point at THAT pin instead of the
    /// sub-patch's own `selected_item`, so the existing widget/curve drivers edit
    /// the config pin with identical UX. Returns `(inner node, module_id,
    /// element_id)` when the override is active for `outer_id`.
    fn nav_config_override(
        &self,
        outer_id: egui_snarl::NodeId,
    ) -> Option<(egui_snarl::NodeId, String, String)> {
        let (o, inner, elem) = self.gamepad_nav.config_nav_sel.as_ref()?;
        if *o != outer_id {
            return None;
        }
        let canvas = &self.tabs[self.active_tab].canvas;
        let sp = nav_scope(&canvas.snarl, outer_id)?;
        // An AutoMap curve navigates as the plain curve it runs.
        let mid = crate::canvas::viewer::curve_ui_module_id(sp.get_node(*inner)?).to_string();
        Some((*inner, mid, elem.clone()))
    }

    /// Resolve the inner module id of the selected sub-patch item, if it's a
    /// Module item.
    #[allow(dead_code)]
    pub(crate) fn nav_selected_module_id(&self, outer_id: egui_snarl::NodeId) -> Option<String> {
        if let Some((_, mid, _)) = self.nav_config_override(outer_id) {
            return Some(mid);
        }
        let canvas = &self.tabs[self.active_tab].canvas;
        let sp = canvas.snarl.get_node(outer_id)?.subpatch.as_ref()?;
        let sel = sp.selected_item?;
        let item = sp.items.get(sel)?;
        if let crate::canvas::node::LayoutItem::Module(m) = item {
            let inner = egui_snarl::NodeId(m.inner_node_id);
            sp.snarl.get_node(inner).map(|n| crate::canvas::viewer::curve_ui_module_id(n).to_string())
        } else {
            None
        }
    }

    /// Resolve the inner node id of the selected sub-patch item, if it's a
    /// Module item.
    pub(crate) fn nav_selected_inner_node(&self, outer_id: egui_snarl::NodeId) -> Option<egui_snarl::NodeId> {
        if let Some((inner, _, _)) = self.nav_config_override(outer_id) {
            return Some(inner);
        }
        let canvas = &self.tabs[self.active_tab].canvas;
        let sp = canvas.snarl.get_node(outer_id)?.subpatch.as_ref()?;
        let sel = sp.selected_item?;
        if let crate::canvas::node::LayoutItem::Module(m) = sp.items.get(sel)? {
            Some(egui_snarl::NodeId(m.inner_node_id))
        } else {
            None
        }
    }

    /// (module_id, element_id) of the selected sub-patch item.
    pub(crate) fn nav_selected_element(&self, outer_id: egui_snarl::NodeId) -> Option<(String, String)> {
        let (mid, elem, item) = match self.nav_config_override(outer_id) {
            Some((_, mid, elem)) => (mid, elem, self.gamepad_nav.config_index),
            None => {
                let canvas = &self.tabs[self.active_tab].canvas;
                let sp = canvas.snarl.get_node(outer_id)?.subpatch.as_ref()?;
                let (mid, elem) = sp_item_element(sp, sp.selected_item?)?;
                (mid, elem, sp.selected_item)
            }
        };
        // On a stop of a module pinned whole (on the Easy body or the config overlay): the
        // widget is that part.
        match (&self.gamepad_nav.module_part, elem.as_str()) {
            (Some(part), "whole_module") if self.gamepad_nav.module_part_item == item => Some((mid, part.clone())),
            _ => Some((mid, elem)),
        }
    }

    /// Numeric-edit descriptor for the selected element, if it edits a single
    /// scalar param: (param_key, lo, hi, step, default). `step` is the per-press
    /// nudge in param units; the continuous stick path scales off (hi-lo). This
    /// table is what lets a generic Value editor drive every numeric widget
    /// (delay, average, dc_filter, oscillator, logic thresholds, …) by its
    /// exposed `element_id`, not just knob/constant.
    pub(crate) fn nav_value_param(&self, outer_id: egui_snarl::NodeId) -> Option<NavParamSpec> {
        let (mid, elem) = self.nav_selected_element(outer_id)?;
        // Param keys + element_ids verified against each module body's pinned
        // dispatch (`render_dragvalue_param` / oscillator rows). Decade stepping
        // for time/sample counts (wide ranges); Linear for 0..1-ish params.
        use NavStep::*;
        let (key, lo, hi, default, step) = match (mid.as_str(), elem.as_str()) {
            ("module.delay", "ms")            => ("delay_ms",   0.0,  60_000.0, 100.0, Decade),
            ("module.average", "samples")     => ("window_ms",  0.5,  5_000.0,  5.0,   Decade),
            ("module.average", "spike_mad")   => ("spike_mad",  0.0,  20.0,     0.0,   Linear),
            ("module.dc_filter", "window_ms") => ("window_ms",  10.0, 60_000.0, 500.0, Decade),
            ("module.dc_filter", "decay_ms")  => ("decay_ms",   10.0, 60_000.0, 200.0, Decade),
            ("logic.delay", "time")           => ("time",       0.0,  60_000.0, 100.0, Decade),
            ("math.quantize", "factor")       => ("factor",     0.0,  10_000.0, 1.0,   Decade),
            ("generator.oscillator", "freq")  => ("freq_param", 0.01, 200.0,    1.0,   Decade),
            ("generator.oscillator", "phase") => ("phase_param",0.0,  1.0,      0.0,   Linear),
            ("logic.counter", "step")         => ("step_param", 0.001,10_000.0, 1.0,   Decade),
            ("processing.gyro_3dof", "lean_threshold") => ("lean_threshold", 0.01, 4.0, 0.3, Linear),
            _ => return None,
        };
        Some(NavParamSpec { key, lo, hi, default, step })
    }

    /// Enum-cycle descriptor for a selected element backed by a String param
    /// with an ordered option set: (param_key, options). South/dpad cycles it.
    /// Superseded by the unified field editor; kept for reference.
    #[allow(dead_code)]
    pub(crate) fn nav_enum_spec(&self, outer_id: egui_snarl::NodeId)
        -> Option<(&'static str, &'static [&'static str])>
    {
        let (mid, elem) = self.nav_selected_element(outer_id)?;
        let d: (&'static str, &'static [&'static str]) = match (mid.as_str(), elem.as_str()) {
            ("generator.oscillator", "shape") =>
                ("shape", &["sine", "triangle", "saw", "square"]),
            ("logic.delay", "mode") =>
                ("mode", &["delay_true", "delay_false"]),
            ("logic.counter", "mode") =>
                ("mode", &["loop", "limit", "bounce", "unlimited"]),
            _ => return None,
        };
        Some(d)
    }

    /// Cycle the selected enum-string element by `dir` (+1/-1), wrapping.
    #[allow(dead_code)]
    pub(crate) fn nav_cycle_enum(&mut self, outer_id: egui_snarl::NodeId, dir: i32) {
        let Some((key, opts)) = self.nav_enum_spec(outer_id) else { return; };
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return; };
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id) else { return; };
        let Some(node) = sp.get_node_mut(inner) else { return; };
        let cur = node.params.get(key).and_then(|v| v.as_str()).unwrap_or(opts[0]);
        let idx = opts.iter().position(|o| *o == cur).unwrap_or(0) as i32;
        let next = opts[(idx + dir).rem_euclid(opts.len() as i32) as usize];
        node.params.insert(key.to_string(), serde_json::Value::String(next.to_string()));
    }

    /// Master field table: every multi-control (and single-control) widget
    /// element maps to its ordered list of editable fields. The unified
    /// multi-field editor (`nav_drive_fields`) walks these. Returns empty for
    /// elements with no nav-editable fields. Verified against the pinned render
    /// functions' param keys.
    pub(crate) fn nav_element_fields(&self, outer_id: egui_snarl::NodeId) -> Vec<NavFieldDef> {
        let Some((mid, elem)) = self.nav_selected_element(outer_id) else { return vec![]; };
        if let Some(fields) = self.nav_jsm_editor_fields(outer_id, &mid, &elem) {
            return fields;
        }
        let canvas = &self.tabs[self.active_tab].canvas;
        let node = self.nav_selected_inner_node(outer_id).and_then(|inner| nav_scope(&canvas.snarl, outer_id)?.get_node(inner));
        element_fields(&mid, &elem, node)
    }

    /// JSM Config's editor fields: its knobs come from the config text the app reads.
    fn nav_jsm_editor_fields(&self, outer_id: egui_snarl::NodeId, mid: &str, elem: &str) -> Option<Vec<NavFieldDef>> {
        // JSM Config's editor pin: one field per numeric setting the config sets,
        // discovered from the TEXT each frame rather than from a table — which is
        // the whole point of the module, and means a setting added while the
        // overlay is open is navigable straight away.
        if mid == "module.jsm" && elem == "editor" {
            // The calibration row comes first, matching where the tune panel
            // draws it — under the curve, above the faders.
            return Some(std::iter::once(NavFieldDef {
                label: "Calibrate RWC".into(),
                field: NavField::JsmCalibrate,
            })
            .chain(self.nav_jsm_knobs(outer_id).into_iter().map(|k| NavFieldDef {
                label: k.label().into(),
                // The fader's KEY, not its name: a pair's two halves share a name.
                field: NavField::JsmValue { name: k.key() },
            }))
            .collect());
        }
        None
    }

    /// Kind of gamepad interaction the selected widget supports.
    pub(crate) fn nav_selected_kind(&self, outer_id: egui_snarl::NodeId) -> NavWidgetKind {
        // Which element this module is pinned as decides what a pad can do with
        // it: a curve module as its dot-graph or as an option row, a JSM config
        // as its editor or as one setting's fader.
        let elem = self.nav_selected_element(outer_id).map(|(_, e)| e);
        match self.nav_selected_module_id(outer_id).as_deref() {
            Some("module.knob") | Some("module.constant") => NavWidgetKind::Value,
            // A JSM setting is a value widget whose value happens to live in the
            // config text rather than in a param.
            Some("module.jsm")
                if elem
                    .as_deref()
                    .and_then(crate::canvas::viewer::jsm_knob_name_of)
                    .is_some() => NavWidgetKind::Value,
            Some("module.dropdown") => NavWidgetKind::Dropdown,
            Some("module.switch") => NavWidgetKind::Toggle,
            Some("module.response_curve")
            | Some("module.vec_response_curve")
            | Some("module.vec_reshape")
            | Some("module.twoway_response_curve")
            | Some("generator.envelope")
                if elem.as_deref() == Some("curve") => NavWidgetKind::Curve,
            // Audio Stream Haptics scope: its EQ points are dot-editable exactly
            // like a response curve (shared curve-dot nav path).
            Some("module.audio_stream_haptics")
                if elem.as_deref() == Some("asth_scope") => NavWidgetKind::Curve,
            Some("module.remapper") | Some("module.map_action")
            | Some("module.automap_combiner") => NavWidgetKind::Remapper,
            // Touch Zones pad "field" element = the grid → line editing; the
            // "cards" element = the mapping list → zone-tab + Learn/Assign flow.
            // Virtual Menu shares both: its field (grid OR radial ring) and its
            // zone-tab cards drive the same TZ nav over the same storage.
            Some("module.touch_zones") | Some("module.menu") | Some("module.area_mapper")
                if elem.as_deref() == Some("field") => NavWidgetKind::TouchZones,
            Some("module.touch_zones") | Some("module.menu") | Some("module.area_mapper")
                if elem.as_deref() == Some("cards") => NavWidgetKind::TouchZoneCards,
            // Gyro lean sections are remapper-family mapping rows (Learn/capture +
            // filter), unlike gyro's other elements which are plain field rows.
            Some("processing.gyro_3dof")
                if matches!(elem.as_deref(), Some("lean_left") | Some("lean_right"))
                => NavWidgetKind::Remapper,
            // Everything else with a field definition (single- or multi-control)
            // routes through the unified multi-field editor.
            _ if !self.nav_element_fields(outer_id).is_empty() => NavWidgetKind::MultiField,
            _ => NavWidgetKind::None,
        }
    }

    /// Adjust the selected widget by a directional `delta`. For value widgets
    /// (knob/constant) this is a continuous nudge; for dropdowns it cycles the
    /// selection by sign(delta).
    pub(crate) fn nav_adjust_selected(&mut self, outer_id: egui_snarl::NodeId, delta: f32) {
        // `delta` arrives normalized to a 0..1-style range by the caller. For
        // generic params we rescale it to the param's own (hi-lo) span so the
        // feel is consistent regardless of units (ms, samples, Hz, …).
        let generic = self.nav_value_param(outer_id);
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return; };
        if let Some(spec) = generic {
            let span = (spec.hi - spec.lo).abs().max(f32::EPSILON);
            let cur = self.get_subpatch_param_f32(outer_id, inner, spec.key).unwrap_or(spec.default);
            let next = (cur + delta * span).clamp(spec.lo, spec.hi);
            self.set_subpatch_param_f32(outer_id, inner, spec.key, next);
            return;
        }
        let jsm_knob = self
            .nav_selected_element(outer_id)
            .and_then(|(_, e)| crate::canvas::viewer::jsm_knob_name_of(&e).map(str::to_string));
        // Armed before the first change, so North can undo the whole tuning pass
        // on this setting rather than just the last nudge.
        if let Some(name) = &jsm_knob {
            self.nav_note_jsm_baseline(outer_id, name);
        }
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id) else { return; };
        let Some(node) = sp.get_node_mut(inner) else { return; };
        match node.module_id.as_str() {
            "module.jsm" => {
                if let Some(name) = jsm_knob {
                    crate::canvas::viewer::jsm_nav_nudge_knob(node, &name, delta);
                }
            }
            "module.knob" => {
                let bipolar = node.params.get("bipolar").and_then(|v| v.as_bool()).unwrap_or(false);
                let (lo, hi) = if bipolar { (-1.0f32, 1.0f32) } else { (0.0f32, 1.0f32) };
                let cur = node.params.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let next = (cur + delta).clamp(lo, hi);
                node.params.insert("value".to_string(), serde_json::Value::from(next as f64));
            }
            "module.constant" => {
                // Constants are unbounded; scale the nudge a bit larger.
                let cur = node.params.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                node.params.insert("value".to_string(),
                    serde_json::Value::from((cur + delta) as f64));
            }
            _ => {}
        }
    }

    /// Proportional (log-ish) adjust for a generic numeric widget. `press` is a
    /// per-frame discrete impulse (±1 from dpad rising), `cont` is the stick X
    /// (-1..1), `fine` halves the rates. The step scales with the value's own
    /// magnitude so wide ranges (0..60000) are usable: ~6%/press coarse,
    /// ~1.5%/press fine; continuous ~120%/s coarse, ~25%/s fine at full stick.
    /// A range-derived floor lets the value climb off exactly 0.
    #[allow(dead_code)]
    pub(crate) fn nav_adjust_generic(&mut self, outer_id: egui_snarl::NodeId,
        press: f32, cont: f32, fine: bool, dt: f32)
    {
        let Some(spec) = self.nav_value_param(outer_id) else { return; };
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return; };
        let cur = self.get_subpatch_param_f32(outer_id, inner, spec.key).unwrap_or(spec.default);
        let (lo, hi) = (spec.lo, spec.hi);

        // Per-press discrete step.
        let press_step = match spec.step {
            // Decade: step = magnitude's decade (1/10/100/…) × {1 coarse, 0.1 fine}.
            // <10 → 1 (fine 0.1); 10–100 → 5? — user wants 5 in the 10–100 band.
            // Use: decade d = 10^floor(log10(v)); coarse = d (with a 5× bump in
            // the [1,10)·d upper half? no — keep simple decade), fine = d/10.
            NavStep::Decade => {
                // Band by the value's decade: 1,10,100,… Coarse step per band:
                //   <10 → 1   |  10–100 → 5  |  100–1000 → 50  |  1000+ → 500 …
                // i.e. 1 in the first band, half-decade above. Fine = coarse/10
                // (so <10 fine = 0.1 ms sub-ms, 10–100 fine = 0.5, etc.).
                let v = (cur - lo).abs().max(1e-6);
                let decade = 10f32.powf(v.log10().floor()).max(1.0); // 1,10,100,…
                let coarse = if decade <= 1.0 { 1.0 } else { decade * 0.5 };
                if fine { coarse * 0.1 } else { coarse }
            }
            // Linear (phase etc.): fixed fraction of the 0..1-ish range.
            NavStep::Linear => {
                let span = (hi - lo).abs().max(f32::EPSILON);
                span * if fine { 0.005 } else { 0.02 }
            }
            NavStep::Fixed(coarse) | NavStep::FixedScaled { coarse, .. } => {
                if fine { coarse * 0.1 } else { coarse }
            }
        };

        // Continuous stick step: an accelerated curve on |cont| (gentle low,
        // fast at full deflection), scaled to the same step magnitude per second.
        let accel = self.settings.cursor_accel.max(1.0);
        let cont_curved = cont.signum() * cont.abs().clamp(0.0, 1.0).powf(accel);
        // At full deflection, ~ (press_step × steps_per_sec). Coarse ≈ 25/s of
        // the press step, fine ≈ 8/s.
        let cont_per_s = press_step * if fine { 8.0 } else { 25.0 };

        let mut delta = 0.0f32;
        if press != 0.0 { delta += press * press_step; }
        if cont != 0.0  { delta += cont_curved * cont_per_s * dt; }
        if delta == 0.0 { return; }

        let next = (cur + delta).clamp(lo, hi);
        self.set_subpatch_param_f32(outer_id, inner, spec.key, next);
    }

    /// Read/write an f32 param on an INNER sub-patch node (inside outer_id's
    /// sub-patch snarl).
    pub(crate) fn get_subpatch_param_f32(&self, outer_id: egui_snarl::NodeId,
        inner: egui_snarl::NodeId, key: &str) -> Option<f32>
    {
        let canvas = &self.tabs[self.active_tab].canvas;
        let sp = nav_scope(&canvas.snarl, outer_id)?;
        sp.get_node(inner)?.params.get(key)?.as_f64().map(|v| v as f32)
    }
}

/// The config tab `step` away from `cur`, wrapping.
///
/// Wrapping rather than stopping: there are usually two or three tabs and they
/// are a ring you cycle, not a list you scroll to the end of. Fewer than two and
/// there is nowhere to go, so the triggers do nothing rather than appearing
/// broken by landing back where they started.
pub(crate) fn next_config_tab(cur: usize, step: i32, count: usize) -> usize {
    if count < 2 {
        return cur.min(count.saturating_sub(1));
    }
    (cur as i32 + step).rem_euclid(count as i32) as usize
}

/// Is the cursor on prose rather than on part of a mapping?
///
/// A comment token, wherever it sits: a line that opens with `#` is one comment
/// token, and so is the tail of `S = SPACE # jump`. Both are places where a key
/// means its character; everywhere else in a config a key means its name.
pub(crate) fn jsm_cursor_is_prose(text: &str, cur: flexinput_engine::eval::JsmCursor) -> bool {
    use flexinput_engine::eval::JsmTokenKind;
    matches!(
        flexinput_engine::eval::jsm_selection(text, cur),
        Some((tok, _, _)) if tok.kind == JsmTokenKind::Comment
    )
}

/// What the virtual keyboard starts holding when it opens on this token.
///
/// Seeded with what is already there, so a comment can be corrected rather than
/// retyped — with two exceptions. A comment's `#` is the LINE's marker, not part
/// of its prose, so it is left behind and put back on landing; and an empty slot
/// is a placeholder rather than something to extend.
pub(crate) fn jsm_typing_seed(text: &str, cur: flexinput_engine::eval::JsmCursor) -> String {
    use flexinput_engine::eval::JsmTokenKind;
    match flexinput_engine::eval::jsm_selection(text, cur) {
        Some((tok, s, e)) => {
            let whole = &text[s..e];
            if tok.kind == JsmTokenKind::Comment {
                whole.trim_start_matches('#').trim_start().to_string()
            } else if whole == flexinput_engine::eval::JSM_SLOT {
                String::new()
            } else {
                whole.to_string()
            }
        }
        None => String::new(),
    }
}

/// What lands on the token, or `None` when nothing should — typing nothing is
/// how you back out by emptying the line, and it must not leave a bare `#` or a
/// hole where a token was.
pub(crate) fn jsm_typing_landing(
    text: &str,
    cur: flexinput_engine::eval::JsmCursor,
    typed: &str,
) -> Option<String> {
    use flexinput_engine::eval::JsmTokenKind;
    if typed.trim().is_empty() {
        return None;
    }
    let comment = matches!(
        flexinput_engine::eval::jsm_selection(text, cur),
        Some((tok, _, _)) if tok.kind == JsmTokenKind::Comment
    );
    Some(if comment { format!("# {typed}") } else { typed.to_string() })
}

#[cfg(test)]
mod typing_seed_tests {
    use super::{jsm_typing_landing, jsm_typing_seed};
    use flexinput_engine::eval::JsmCursor as Cur;

    /// Which half of the board you get is decided by the line, not the token:
    /// a config is mostly names, and typing those out letter by letter would be
    /// the wrong default by a long way.
    #[test]
    fn only_a_comment_puts_the_keyboard_into_typing() {
        use super::jsm_cursor_is_prose as prose;
        let text = "S = SPACE # jump\n# a note of its own\nGYRO_SENS = 2\n\n";
        assert!(prose(text, Cur { line: 0, token: 3 }), "the tail of a mapping line");
        assert!(prose(text, Cur { line: 1, token: 0 }), "a line that opens with #");
        // Everywhere else a key stands for its name.
        assert!(!prose(text, Cur { line: 0, token: 0 }), "a button");
        assert!(!prose(text, Cur { line: 0, token: 2 }), "what it is bound to");
        assert!(!prose(text, Cur { line: 2, token: 0 }), "a setting");
        assert!(!prose(text, Cur { line: 2, token: 2 }), "its value");
        assert!(!prose(text, Cur { line: 3, token: 0 }), "a blank line");
    }

    #[test]
    fn the_keyboard_opens_holding_what_is_already_there() {
        let text = "S = SPACE # jump, obviously\nGYRO_SENS = ?\n\n";
        // A comment opens without its marker: that is the line's, and the
        // typist is editing prose.
        let seed = jsm_typing_seed(text, Cur { line: 0, token: 3 });
        assert_eq!(seed, "jump, obviously");
        // An ordinary token opens holding itself, so it can be corrected.
        assert_eq!(jsm_typing_seed(text, Cur { line: 0, token: 2 }), "SPACE");
        // An empty slot is a placeholder, not text to extend.
        assert_eq!(jsm_typing_seed(text, Cur { line: 1, token: 2 }), "");
        // And a blank line has nothing to hold.
        assert_eq!(jsm_typing_seed(text, Cur { line: 2, token: 0 }), "");
    }

    #[test]
    fn what_was_typed_lands_as_the_token_it_replaces() {
        let text = "S = SPACE # jump, obviously\n";
        let comment = Cur { line: 0, token: 3 };
        // The marker goes back on, so the typist never has to type it.
        assert_eq!(
            jsm_typing_landing(text, comment, "jump").as_deref(),
            Some("# jump")
        );
        // Anywhere else, what was typed IS the token.
        assert_eq!(
            jsm_typing_landing(text, Cur { line: 0, token: 2 }, "LMOUSE").as_deref(),
            Some("LMOUSE")
        );
        // Typing nothing is not an edit: it must not leave a bare `#` behind,
        // nor a hole where a token was.
        assert!(jsm_typing_landing(text, comment, "").is_none());
        assert!(jsm_typing_landing(text, comment, "   ").is_none());
        assert!(jsm_typing_landing(text, Cur { line: 0, token: 2 }, "").is_none());
    }

    /// Opening the keyboard on a comment and landing it unchanged leaves the
    /// line exactly as it was — the marker comes off and goes back on.
    #[test]
    fn a_comment_survives_a_round_trip_through_the_keyboard() {
        for text in [
            "S = SPACE # jump, obviously\n",
            "# a whole line of note\n",
            "GYRO_SENS = 2 #tight\n",
        ] {
            let line_tokens = flexinput_engine::eval::jsm_tokens_at(text, 0).len();
            let at = Cur { line: 0, token: line_tokens - 1 };
            let seed = jsm_typing_seed(text, at);
            let landing = jsm_typing_landing(text, at, &seed).expect("a comment to land");
            let out = flexinput_engine::eval::jsm_cursor_replace(text, at, &landing);
            // `# tight` rather than `#tight`: one space after the marker is the
            // spelling this side writes, and it is the only thing that may move.
            assert_eq!(out.replace("# ", "#"), text.replace("# ", "#"), "{text:?}");
        }
    }
}

impl crate::app::FlexInputApp {
    /// Move the JSM editor to the next or previous config tab, wrapping.
    ///
    /// Wrapping rather than stopping: there are usually two or three tabs and
    /// they are a ring you cycle, not a list you scroll to the end of.
    fn nav_cycle_jsm_tab(&mut self, outer_id: egui_snarl::NodeId, step: i32) {
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return };
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id)
        else { return };
        let Some(node) = sp.get_node_mut(inner) else { return };
        let count = node
            .params
            .get("jsm_tabs")
            .and_then(|v| v.as_array())
            .map(|a| a.len())
            .unwrap_or(0);
        let cur = node.params.get("jsm_active_tab").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let next = next_config_tab(cur, step, count);
        node.params.insert("jsm_active_tab".into(), serde_json::Value::from(next as u64));
        // A different tab is a different config, so the cursor starts again
        // rather than pointing at a token that may not exist there.
        self.gamepad_nav.jsm_cursor = Default::default();
    }

    /// The sub-patch whose pin nav is driving: the config overlay's selection
    /// when one is up, else the tab canvas's own sub-patch.
    ///
    /// The plain "first sub-patch on the canvas" answer is wrong whenever the
    /// overlay is driving a pin from somewhere else, and a shortcut guard that
    /// asks the wrong node simply never fires.
    pub(crate) fn nav_driving_outer_id(&self) -> Option<egui_snarl::NodeId> {
        if let Some((o, _, _)) = self.gamepad_nav.config_nav_sel.as_ref() {
            return Some(*o);
        }
        self.nav_active_outer_id()
    }

    /// Is a JSM editor the current selection, at any level?
    ///
    /// Selection is enough — not "entered". The bumpers pick which of the
    /// editor's two panes you are about to work in, so they have to belong to it
    /// before you commit to one, and a shortcut that flips the app's tabs out
    /// from under a selected editor is never what was meant.
    pub(crate) fn nav_jsm_editor_selected(&self) -> bool {
        self.nav_driving_outer_id().is_some_and(|o| self.nav_is_jsm_editor(o))
    }

    /// Whether the JSM editor that's selected takes the bumpers for its two panes: an editor
    /// pinned by itself. One that is a stop of a module pinned whole has its faders as stops
    /// of their own, so there the bumpers stay the layout's.
    pub(crate) fn nav_jsm_takes_bumpers(&self) -> bool {
        self.nav_driving_outer_id().is_some_and(|o| self.nav_is_jsm_editor(o) && !self.nav_on_widget_part(o))
    }

    /// Whether the selection is a stop of a module pinned whole (on the Easy body or the
    /// config overlay) - the part [`Self::nav_selected_element`] names - rather than an
    /// element pinned by itself.
    pub(crate) fn nav_on_widget_part(&self, outer_id: egui_snarl::NodeId) -> bool {
        let item = match self.nav_config_override(outer_id) {
            Some((_, _, elem)) if elem == "whole_module" => self.gamepad_nav.config_index,
            Some(_) => return false,
            None => {
                let canvas = &self.tabs[self.active_tab].canvas;
                let Some(sp) = canvas.snarl.get_node(outer_id).and_then(|n| n.subpatch.as_ref()) else { return false };
                let Some(sel) = sp.selected_item else { return false };
                match sp_item_element(sp, sel) {
                    Some((_, elem)) if elem == "whole_module" => Some(sel),
                    _ => return false,
                }
            }
        };
        self.gamepad_nav.module_part.is_some() && self.gamepad_nav.module_part_item == item
    }

    /// Is the selection a pinned JSM editor (rather than one of its faders)?
    pub(crate) fn nav_is_jsm_editor(&self, outer_id: egui_snarl::NodeId) -> bool {
        matches!(
            self.nav_selected_element(outer_id).as_ref().map(|(m, e)| (m.as_str(), e.as_str())),
            Some(("module.jsm", "editor"))
        )
    }

    /// One line for the focus HUD: the method South would start, or how far the
    /// sweep already running has turned.
    pub(crate) fn nav_jsm_cal_summary(&self, outer_id: egui_snarl::NodeId) -> String {
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return String::new() };
        let axis = self
            .get_subpatch_param_str(outer_id, inner, "cal_measure")
            .filter(|a| a == "pitch" || a == "yaw");
        match axis {
            Some(a) => {
                let deg = nav_scope(&self.tabs[self.active_tab]
                    .canvas.snarl, outer_id)
                    .and_then(|sp| sp.get_node(inner))
                    .and_then(|n| {
                        let at = flexinput_engine::eval::jsm_cal_deg_out(n.outputs.len());
                        n.extra.last_out.get(at).copied().flatten()
                    })
                    .map(|s| s.as_float())
                    .unwrap_or(0.0);
                let target = if a == "yaw" { 360.0 } else { 180.0 };
                format!("{:.0}° / {target:.0}°", deg.abs())
            }
            None => {
                let pending = self
                    .get_subpatch_param_str(outer_id, inner, "cal_pending")
                    .filter(|p| p == "pitch" || p == "yaw")
                    .unwrap_or_else(|| "yaw".into());
                if pending == "pitch" { "↕180°".into() } else { "↔360°".into() }
            }
        }
    }

    /// The tune panel's calibration row, and whether it took the pad: South on it pins
    /// the Real World Calibration widget to the config overlay, where the calibration is
    /// run over the game (`crate::rws_cal`), exactly as RWS Aim's button does. The panel
    /// that used to unfold under the row - a second, smaller copy of the same procedure -
    /// is gone.
    fn nav_drive_jsm_calibrate(
        &mut self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
        nav: &crate::gamepad_nav::NavInput,
        rt_rising: bool,
    ) -> bool {
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return false };
        let south = nav.is_rising("btn_south") || rt_rising;
        // Field 0 is the calibration row (see `nav_fields_for`), and only the fader pane
        // has fields at all.
        let on_the_row = self.gamepad_nav.jsm_pane == crate::gamepad_nav::JsmPane::Tune
            && self.gamepad_nav.field_index == 0;
        if !(south && on_the_row) {
            return false;
        }
        crate::rws_cal::request_pin(ctx, super::nav_path(outer_id), inner.0);
        self.nav_jsm_cal_wrote(ctx);
        true
    }

    /// These are direct writes into the tab's embedded sub-patch copy, so bump
    /// the canvas generation (no undo entry — calibration state is transient) and
    /// an open sub-patch editor re-pulls instead of writing its stale copy back.
    fn nav_jsm_cal_wrote(&mut self, ctx: &egui::Context) {
        let canvas = &mut self.tabs[self.active_tab].canvas;
        canvas.mutation_gen = canvas.mutation_gen.wrapping_add(1);
        ctx.request_repaint();
    }

    /// Drive the command list while it is open, and say whether it took the pad.
    ///
    /// The pad only ever says which WAY to move — one row, one group, or that
    /// row — and the list resolves it against what the filter actually left in
    /// it. Sending an index instead would mean keeping a second copy here of
    /// what is on screen, and two answers to that question eventually disagree.
    fn nav_drive_jsm_list(
        &mut self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
        nav: &crate::gamepad_nav::NavInput,
        step_dir: Option<crate::gamepad_nav::NavDir>,
        rt_rising: bool,
        lt_rising: bool,
    ) -> bool {
        use crate::gamepad_nav::NavDir;
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return false };
        let mut list = crate::canvas::viewer::command_list_state(ctx, inner);
        self.gamepad_nav.jsm_list_open = list.open;
        if !list.open {
            return false;
        }
        match step_dir {
            Some(NavDir::Up) => list.step -= 1,
            Some(NavDir::Down) => list.step += 1,
            _ => {}
        }
        // A hundred and fifty names is not a walk. The list is already grouped
        // for reading, so the triggers jump by heading.
        list.group_step += (rt_rising as i32) - (lt_rising as i32);
        if nav.is_rising("btn_south") {
            list.confirm = true;
        }
        // East closes it, and so do the two buttons that open it. A panel you
        // open with one button and close with another is one you close by
        // guessing.
        if nav.is_rising("btn_east")
            || nav.is_rising("btn_west")
            || nav.is_rising("btn_north")
        {
            list.open = false;
        }
        crate::canvas::viewer::set_command_list_state(ctx, inner, list);
        // Keep publishing the cursor even though this driver handles everything
        // itself. The body treats a cursor it hasn't heard about for a few
        // passes as gone, and a pick with no cursor lands at the END of the
        // config — which is what "South inserts nothing" looked like, because
        // the insertion was off the bottom of the editor.
        crate::canvas::viewer::publish_jsm_cursor(ctx, inner, self.gamepad_nav.jsm_cursor);
        true
    }

    /// Open the virtual keyboard on the cursor's token.
    ///
    /// The purpose comes from the grammar, the same way the command list's
    /// contents do: where a binding is legal, a key stands for the name JSM
    /// binds it by; everywhere else the keyboard types characters, seeded with
    /// what the token already says so it can be edited rather than retyped.
    fn nav_open_jsm_keyboard(
        &mut self,
        ctx: &egui::Context,
        inner: egui_snarl::NodeId,
        text: &str,
        cur: flexinput_engine::eval::JsmCursor,
    ) {
        use crate::gamepad_nav::{JsmSlot, PickerUse};
        use flexinput_engine::eval::JsmKind;
        // Which side of the line the pick will land on decides which vocabulary
        // the board's keys stand for — the same grammar the command list reads.
        let kinds = flexinput_engine::eval::jsm_kinds_at(text, cur);
        self.gamepad_nav.kbm_slot = if kinds.contains(&JsmKind::Binding) {
            JsmSlot::Value
        } else if kinds.is_empty() {
            // A setting's value: a number goes there, and a number comes from
            // the stick.
            JsmSlot::Neither
        } else {
            JsmSlot::Name
        };
        // A comment is the one place in a config where characters are the point;
        // everywhere else a key stands for its NAME. Deciding by the line rather
        // than by the position means the board behaves the same wherever you are
        // on a line of mappings — and a config is mostly names, so typing them
        // out letter by letter would be the wrong default by a long way.
        let naming = !jsm_cursor_is_prose(text, cur);
        self.gamepad_nav.kbm_picker_use = if naming { PickerUse::JsmName } else { PickerUse::Text };
        self.gamepad_nav.kbm_text = jsm_typing_seed(text, cur);
        self.gamepad_nav.kbm_text_caps = false;
        self.gamepad_nav.kbm_text_done = None;
        // A card edit still open ends before the session moves to this node.
        self.finish_picker_card_edit();
        self.gamepad_nav.kbm_picker_node = Some(inner);
        self.gamepad_nav.kbm_picker_path = Vec::new();
        self.gamepad_nav.kbm_picker_touch_zones = false;
        self.gamepad_nav.kbm_picker_kbm_only = false;
        self.gamepad_nav.kbm_picker_exclude = None;
        // Left over from whatever opened the picker last; they belong to the
        // chord purpose, and a stale one would answer for this session.
        self.gamepad_nav.kbm_picker_phase_key = None;
        self.gamepad_nav.kbm_picker_draft_key = String::new();
        self.gamepad_nav.kbm_picker_in_key = None;
        self.gamepad_nav.kbm_picker_inputs = false;
        self.gamepad_nav.kbm_picker_list = None;
        self.gamepad_nav.kbm_picker_stage = crate::kbm_picker::PickStage::Output;
        // A line starts with a button; everything after it is most often a key.
        self.gamepad_nav.kbm_picker_tab =
            if naming && self.gamepad_nav.kbm_slot == crate::gamepad_nav::JsmSlot::Name {
                crate::kbm_picker::PickerTab::Gamepad
            } else {
                crate::kbm_picker::PickerTab::Kbm
            };
        self.gamepad_nav.kbm_picker_idx = 0;
        self.gamepad_nav.kbm_picker_open = true;
        // Where it renders is decided centrally (over the game while the config
        // overlay is up, in the main window otherwise), so nothing to set here.
        self.gamepad_nav.kbm_picker_viewport = None;
        let _ = ctx;
    }

    /// Put what the keyboard typed under the cursor.
    ///
    /// A comment keeps its `#`: the typist edited the prose, and re-typing the
    /// marker every time would be a marker they could also forget. Nothing typed
    /// is no edit — that is how cancelling by emptying the line reads.
    fn nav_apply_jsm_typed(
        &mut self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
        inner: egui_snarl::NodeId,
        typed: &str,
    ) {
        let text = self.nav_jsm_text(outer_id);
        let cur = flexinput_engine::eval::jsm_cursor_clamped(&text, self.gamepad_nav.jsm_cursor);
        let Some(landing) = jsm_typing_landing(&text, cur, typed) else {
            crate::canvas::viewer::publish_jsm_cursor(ctx, inner, self.gamepad_nav.jsm_cursor);
            return;
        };
        // Typing a trigger effect's mode gives the line that mode's numbers.
        let edited = flexinput_engine::eval::jsm_replace_word(&text, cur, &landing);
        self.nav_set_jsm_text(outer_id, &edited);
        // A whole word arrived at once, so an `@Name` in it is finished.
        crate::canvas::viewer::request_jsm_port_sync(ctx);
        self.gamepad_nav.jsm_cursor = flexinput_engine::eval::jsm_cursor_clamped(&edited, cur);
        crate::canvas::viewer::publish_jsm_cursor(ctx, inner, self.gamepad_nav.jsm_cursor);
    }

    /// Open the command list from the pad.
    fn nav_open_jsm_list(&mut self, ctx: &egui::Context, inner: egui_snarl::NodeId) {
        let mut list = crate::canvas::viewer::command_list_state(ctx, inner);
        list.open = true;
        list.index = 0;
        // A filter left behind by the mouse would hide most of the list from a
        // pad, which has no way to see it or clear it.
        list.filter.clear();
        crate::canvas::viewer::set_command_list_state(ctx, inner, list);
        self.gamepad_nav.jsm_list_open = true;
    }

    /// Is the command list up on the editor nav is driving?
    pub(crate) fn nav_jsm_list_open(&self, ctx: &egui::Context) -> bool {
        self.nav_driving_outer_id()
            .filter(|o| self.nav_is_jsm_editor(*o))
            .and_then(|o| self.nav_selected_inner_node(o))
            .is_some_and(|inner| crate::canvas::viewer::command_list_state(ctx, inner).open)
    }

    /// Walk the config with the token cursor.
    ///
    /// Up/down is a line, left/right is a token — the shape of a JSM line is a
    /// name, an `=` and a value, and every edit worth making from a pad replaces
    /// one of those whole. A character cursor would turn each into a dozen
    /// presses and leave you guessing which side of a word you were on.
    fn nav_drive_jsm_text(
        &mut self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
        nav: &crate::gamepad_nav::NavInput,
        step_dir: Option<crate::gamepad_nav::NavDir>,
    ) {
        use crate::gamepad_nav::NavDir;
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return };
        // The body may have moved the cursor: picking from the command list
        // puts it on whatever the new line still needs. Adopt that first, or
        // the publish at the end of this function would drag it back.
        if let Some(at) = crate::canvas::viewer::take_jsm_cursor_request(ctx, inner) {
            self.gamepad_nav.jsm_cursor = at;
        }
        // And the keyboard may have finished typing something for us. Taken only
        // when it is addressed to this node, so another consumer's result isn't
        // swallowed on the way past.
        let typed_for_us =
            matches!(self.gamepad_nav.kbm_text_done.as_ref(), Some((n, _)) if *n == inner);
        if typed_for_us {
            if let Some((_, typed)) = self.gamepad_nav.kbm_text_done.take() {
                self.nav_apply_jsm_typed(ctx, outer_id, inner, &typed);
                return;
            }
        }
        let text = self.nav_jsm_text(outer_id);
        let mut cur = flexinput_engine::eval::jsm_cursor_clamped(&text, self.gamepad_nav.jsm_cursor);

        // South is the editor's modifier, held rather than tapped, because East
        // is spoken for: it backs out of the widget everywhere in this app, and
        // a delete that shared it would be one slip from losing your place.
        // Holding South and tapping West is a thumb-roll you can do without
        // looking, which is the bar an editing chord has to clear.
        let holding = nav.pressed.contains("btn_south");
        // South + left/right opens an empty slot on that side and moves onto it.
        // Replacing is what the cursor does on its own, so without this there is
        // no way to ADD anything — every pick would land on the token you are
        // standing on, and `N = 2` could never become `N = 2 1`.
        //
        // The dpad only, and only on the press. The stick auto-repeats, and a
        // held stick would spray slots down the line faster than you could see.
        if holding {
            let right = nav.is_rising("dpad_right");
            let left = nav.is_rising("dpad_left");
            if right || left {
                let (edited, at) = flexinput_engine::eval::jsm_insert_slot(&text, cur, right);
                self.nav_set_jsm_text(outer_id, &edited);
                self.gamepad_nav.jsm_cursor = at;
                crate::canvas::viewer::publish_jsm_cursor(ctx, inner, at);
                crate::canvas::viewer::publish_jsm_chord(ctx, inner, true);
                return;
            }
            // Up and down open a whole line instead, on that side, and stand on
            // it. A config is a list of lines, so "another one of these" is the
            // edit you make right after getting one line right — and until now
            // the pad could only reach a line that happened to be blank already.
            let down = nav.is_rising("dpad_down");
            let up = nav.is_rising("dpad_up");
            if down || up {
                let (edited, at) = flexinput_engine::eval::jsm_insert_line(&text, cur, down);
                self.nav_set_jsm_text(outer_id, &edited);
                self.gamepad_nav.jsm_cursor = at;
                crate::canvas::viewer::publish_jsm_cursor(ctx, inner, at);
                crate::canvas::viewer::publish_jsm_chord(ctx, inner, true);
                return;
            }
        }
        // Select steps the value under the cursor through the words its setting
        // takes — `GYRO_SPACE = ?` to LOCAL, PLAYER_TURN… — and back with South
        // held. The words come from asking the parser, so it only ever offers
        // what the line will accept. The app's own Select (Alt-Tab) stands aside
        // while this editor is being edited — see `nav_claimed_buttons`.
        if nav.is_rising("btn_back") {
            let dir = if holding { -1 } else { 1 };
            if let Some(edited) = flexinput_engine::eval::jsm_cycle_value(&text, cur, dir) {
                self.nav_set_jsm_text(outer_id, &edited);
                // One word for another: the cursor stays on it, to step again.
                crate::canvas::viewer::publish_jsm_cursor(ctx, inner, cur);
                crate::canvas::viewer::publish_jsm_chord(ctx, inner, holding);
            }
            return;
        }
        // West on its own opens the list of what can legally stand where the
        // cursor is. Held, the same button deletes — see below.
        if !holding && nav.is_rising("btn_west") {
            self.nav_open_jsm_list(ctx, inner);
            crate::canvas::viewer::publish_jsm_cursor(ctx, inner, cur);
            return;
        }
        // North opens the virtual keyboard — the same grid the Remapper picks
        // keys on, since a pad user already knows where its letters are.
        //
        // What a key MEANS there depends on the cursor. Where a binding goes, one
        // key gives the name JSM binds it by (SPACE, LMOUSE) and that is the
        // whole gesture. Anywhere else the keyboard types characters, which is
        // the only way a pad can write a comment, a quoted config-file name, or
        // one of the words a setting takes that no list here knows.
        if !holding && nav.is_rising("btn_north") {
            self.nav_open_jsm_keyboard(ctx, inner, &text, cur);
            crate::canvas::viewer::publish_jsm_cursor(ctx, inner, cur);
            return;
        }
        if holding && nav.is_rising("btn_west") {
            let edited = flexinput_engine::eval::jsm_cursor_delete(&text, cur);
            if edited != text {
                self.nav_set_jsm_text(outer_id, &edited);
                self.gamepad_nav.jsm_cursor =
                    flexinput_engine::eval::jsm_cursor_clamped(&edited, cur);
                crate::canvas::viewer::publish_jsm_cursor(ctx, inner, self.gamepad_nav.jsm_cursor);
            }
            return;
        }

        // The stick, held down, is how a number gets typed: the command list can
        // offer names and only names, so without this every numeric setting a
        // pad wrote would stay `GYRO_SENS = ?`.
        //
        // One deflection is one step, which is why the latch exists — an axis
        // held for a fifth of a second would run the value off the end of its
        // range before you could let go. The step comes from the setting's own
        // range, and the stick has to be pushed clearly along one axis, for the
        // same reason walking the faders does: a diagonal must not quietly mean
        // both things.
        if holding {
            let y = nav.lstick.y;
            /// How far past centre counts as a deflection, and how far back
            /// counts as letting go. Two thresholds, so a stick resting just
            /// shy of the line can't chatter.
            const ENGAGE: f32 = 0.6;
            const RELEASE: f32 = 0.35;
            if y.abs() < RELEASE {
                self.gamepad_nav.jsm_scrub = 0;
            }
            let dir = if y.abs() >= ENGAGE && Self::nav_axis_is_clear(nav.lstick, true) {
                if y > 0.0 { 1 } else { -1 }
            } else {
                0
            };
            if dir != 0 && dir != self.gamepad_nav.jsm_scrub {
                self.gamepad_nav.jsm_scrub = dir;
                if let Some(edited) = flexinput_engine::eval::jsm_scrub_number(&text, cur, dir) {
                    self.nav_set_jsm_text(outer_id, &edited);
                    // The token keeps its place: the text under it changed, and
                    // the cursor has to stay on the number to walk it again.
                    crate::canvas::viewer::publish_jsm_cursor(ctx, inner, cur);
                    crate::canvas::viewer::publish_jsm_chord(ctx, inner, true);
                    return;
                }
            }
        } else {
            self.gamepad_nav.jsm_scrub = 0;
        }

        // While the modifier is down the directions belong to the chord, so the
        // cursor stays put — otherwise opening a slot would also walk away from
        // the one you just opened.
        if let (Some(dir), false) = (step_dir, holding) {
            let (dx, dy) = match dir {
                NavDir::Left => (-1, 0),
                NavDir::Right => (1, 0),
                NavDir::Up => (0, -1),
                NavDir::Down => (0, 1),
            };
            cur = flexinput_engine::eval::jsm_cursor_moved(&text, cur, dx, dy);
        }
        self.gamepad_nav.jsm_cursor = cur;
        // While South is held the pad is composing a chord, so tell the body to
        // say so — a modifier with no sign it is down is a modifier people press
        // twice.
        crate::canvas::viewer::publish_jsm_chord(ctx, inner, holding);
        // The body draws the highlight from this; publishing it here keeps the
        // cursor in one place rather than a copy per viewport.
        crate::canvas::viewer::publish_jsm_cursor(ctx, inner, cur);
    }

    /// Does Select have words to step through at the text cursor? For the legend,
    /// which offers it only where it does something.
    pub(crate) fn nav_jsm_value_has_options(&self) -> bool {
        let Some(outer) = self.nav_driving_outer_id() else { return false };
        if !self.nav_is_jsm_editor(outer) {
            return false;
        }
        let text = self.nav_jsm_text(outer);
        let cur = flexinput_engine::eval::jsm_cursor_clamped(&text, self.gamepad_nav.jsm_cursor);
        !flexinput_engine::eval::jsm_value_options(&text, cur).is_empty()
    }

    /// Write the config text back to the selected JSM node's active tab.
    fn nav_set_jsm_text(&mut self, outer_id: egui_snarl::NodeId, text: &str) {
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return };
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id)
        else { return };
        let Some(node) = sp.get_node_mut(inner) else { return };
        crate::canvas::viewer::jsm_set_active_text(node, text);
    }

    /// The active tab's text for the selected JSM node.
    fn nav_jsm_text(&self, outer_id: egui_snarl::NodeId) -> String {
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return String::new() };
        let canvas = &self.tabs[self.active_tab].canvas;
        nav_scope(&canvas.snarl, outer_id)
            .and_then(|sp| sp.get_node(inner))
            .map(crate::canvas::viewer::jsm_active_text)
            .unwrap_or_default()
    }

    /// Are the selected element's fields stacked in a column rather than laid out
    /// in a row? Decides which stick/dpad axis walks between them.
    fn nav_fields_are_a_column(&self, outer_id: egui_snarl::NodeId) -> bool {
        matches!(
            self.nav_selected_element(outer_id).as_ref().map(|(m, e)| (m.as_str(), e.as_str())),
            Some(("module.jsm", "editor"))
        )
    }

    /// Is the stick pointed clearly enough along one axis to mean it?
    ///
    /// A stick pushed near a diagonal used to register on both axes, so adjusting
    /// one setting could slip focus onto the next and carry on editing THAT —
    /// with nothing to show it had happened until the config was wrong. Below the
    /// engage threshold the direction came from the dpad, which is unambiguous.
    fn nav_axis_is_clear(stick: egui::Vec2, column: bool) -> bool {
        /// How much the walking axis must beat the other by.
        const MARGIN: f32 = 1.6;
        if stick.length() < crate::gamepad_nav::FIELD_STICK_ENGAGE {
            return true;
        }
        let (walk, cross) = if column {
            (stick.y.abs(), stick.x.abs())
        } else {
            (stick.x.abs(), stick.y.abs())
        };
        walk >= cross * MARGIN
    }

    /// Below this the left stick counts as back at neutral, releasing the walk
    /// latch (`GamepadNav::stick_walk_latch`).
    const NAV_STICK_NEUTRAL: f32 = 0.2;

    /// A stick's deflection along the axis that edits a value, with the first
    /// fifth of it ignored and the rest rescaled to start from zero. A thumb
    /// pushing along the OTHER axis always leaks a little into this one; that
    /// leak shouldn't edit anything.
    fn nav_edit_axis(v: f32) -> f32 {
        const DEAD: f32 = 0.2;
        if v.abs() < DEAD {
            0.0
        } else {
            v.signum() * (v.abs() - DEAD) / (1.0 - DEAD)
        }
    }

    /// Does tuning this setting hand the LEFT stick to the game?
    ///
    /// If it does, that stick is not nav's to use — you would be aiming and
    /// adjusting with the same thumb, and the adjustment would drive the game.
    pub(crate) fn nav_tuning_takes_lstick(&self, outer_id: egui_snarl::NodeId, name: &str) -> bool {
        use flexinput_engine::eval::{JsmFeel, JsmHand};
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return false };
        let canvas = &self.tabs[self.active_tab].canvas;
        let Some(node) = nav_scope(&canvas.snarl, outer_id)
            .and_then(|sp| sp.get_node(inner))
        else {
            return false;
        };
        let text = crate::canvas::viewer::jsm_active_text(node);
        let cfg = flexinput_engine::eval::jsm_compile(&text, &[]);
        matches!(
            flexinput_engine::eval::jsm_feel_of(&cfg, name),
            JsmFeel::Stick(JsmHand::Left) | JsmFeel::GyroAndStick(JsmHand::Left)
        )
    }

    /// Is there enough of this field left on screen to ring?
    ///
    /// A scrolling strip publishes each row clipped to the band actually visible,
    /// so a row scrolled out comes back empty. Ringing that drew a highlight
    /// across the container's edge, pointing at a control nobody could see.
    pub(crate) fn nav_ring_is_worth_drawing(r: &egui::Rect) -> bool {
        r.width() > 2.0 && r.height() > 2.0
    }

    #[cfg(test)]
    pub(crate) fn nav_axis_is_clear_for_test(stick: egui::Vec2, column: bool) -> bool {
        Self::nav_axis_is_clear(stick, column)
    }

    #[cfg(test)]
    pub(crate) fn nav_edit_axis_for_test(v: f32) -> f32 {
        Self::nav_edit_axis(v)
    }

    /// Remember what a JSM setting was worth before the pad started changing it,
    /// so North can put it back. Re-armed whenever the focus moves to a different
    /// setting.
    fn nav_note_jsm_baseline(&mut self, outer_id: egui_snarl::NodeId, name: &str) {
        if self.gamepad_nav.jsm_baseline.as_ref().is_some_and(|(n, _)| n == name) {
            return;
        }
        let value = self.nav_jsm_knobs(outer_id).into_iter().find(|k| k.key() == name).map(|k| k.value);
        self.gamepad_nav.jsm_baseline = value.map(|v| (name.to_string(), v));
    }

    /// Put a JSM setting back to what it was before this tuning pass.
    fn nav_restore_jsm_baseline(&mut self, outer_id: egui_snarl::NodeId,
        inner: egui_snarl::NodeId, name: &str)
    {
        let Some((_, want)) = self.gamepad_nav.jsm_baseline.clone().filter(|(n, _)| n == name)
        else { return; };
        let Some(k) = self.nav_jsm_knobs(outer_id).into_iter().find(|k| k.key() == name)
        else { return; };
        if (k.value - want).abs() < f32::EPSILON {
            return;
        }
        // Expressed as a nudge, so it goes through the one path that rewrites the
        // text — there is no second way to set a JSM value.
        let span = (k.hi - k.lo).abs().max(f32::EPSILON);
        self.nav_adjust_jsm_knob(outer_id, inner, name, (want - k.value) / span);
    }

    /// The numeric settings the selected JSM node's active tab sets.
    ///
    /// Read fresh from the config text every call — it is the source of truth,
    /// and a setting typed into the editor while the overlay is open should be
    /// navigable on the next frame without any registration step.
    pub(crate) fn nav_jsm_knobs(
        &self,
        outer_id: egui_snarl::NodeId,
    ) -> Vec<flexinput_engine::eval::JsmKnob> {
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return vec![] };
        let canvas = &self.tabs[self.active_tab].canvas;
        nav_scope(&canvas.snarl, outer_id)
            .and_then(|sp| sp.get_node(inner))
            .map(crate::canvas::viewer::jsm_knobs_of)
            .unwrap_or_default()
    }

    /// Pad buttons the widget being edited takes for itself, away from the
    /// app-wide shortcuts they normally drive (Select → Alt-Tab; Start → presets,
    /// hold for Settings).
    ///
    /// Strictly contextual: only while a widget is ENTERED (edit level
    /// `Editing`, a card list's `RemapScroll` / `TzCards` / `RemapCard`, or a
    /// card picked up to move — `RemapMove`), and only for the widgets listed
    /// here. Anywhere else the app's shortcuts keep working exactly as before. To give another widget Select or Start, add it here
    /// and handle the button in that widget's driver.
    pub(crate) fn nav_claimed_buttons(&self) -> &'static [&'static str] {
        use crate::gamepad_nav::EditLevel;
        let Some(outer) = self.nav_driving_outer_id() else { return &[] };
        // A JSM fader whose setting takes a pair, walked onto or entered: Select splits or
        // joins it (`nav_jsm_pair_select`).
        if self.nav_jsm_pair_action().is_some() {
            return &["btn_back"];
        }
        match self.gamepad_nav.edit_level {
            // Select splits / joins a pair setting's faders in the Tune pane,
            // and steps a setting's value through its words in the text pane.
            EditLevel::Editing if self.nav_is_jsm_editor(outer) => &["btn_back"],
            // A card list: Select opens the picker on the focused card's input,
            // Start on its output (the draft's, from the action row) — each only
            // where its cards have that side (`nav_card_picker_sides`).
            EditLevel::RemapScroll | EditLevel::RemapCard | EditLevel::TzCards => {
                match self.nav_card_picker_sides(outer) {
                    (true, true) => &["btn_back", "btn_start"],
                    (true, false) => &["btn_back"],
                    (false, true) => &["btn_start"],
                    (false, false) => &[],
                }
            }
            // Nothing else acts while a card is picked up to move (any card list).
            EditLevel::RemapMove => &["btn_back", "btn_start"],
            _ => &[],
        }
    }

    /// The buttons what the pad is working in acts on right now, which every shortcut the
    /// user assigns gives way to (`publish_nav_claims`, and the layout's tab chord): the widget
    /// being edited, a list or panel open over everything, and at the walk a selected
    /// widget's own buttons. Not the walk's D-pad and face buttons: those are getting about,
    /// and the Home + D-pad shortcuts are made of them.
    pub(crate) fn nav_context_buttons(&self) -> Vec<&'static str> {
        use crate::gamepad_nav::EditLevel as L;
        const DPAD: [&str; 4] = ["dpad_up", "dpad_down", "dpad_left", "dpad_right"];
        const FACE: [&str; 4] = ["btn_south", "btn_east", "btn_west", "btn_north"];
        const TRIGGERS: [&str; 2] = ["btn_lt_dig", "btn_rt_dig"];
        const BUMPERS: [&str; 2] = ["btn_lb", "btn_rb"];
        let g = &self.gamepad_nav;
        let mut out: Vec<&'static str> = Vec::new();
        // A list or a panel over everything has the pad while it's up: the Choose picker, the
        // press-mode list, the MIDI editor, the presets, the gamepad settings.
        if g.kbm_picker_open || g.press_mode_open || g.midi_modal.is_some() || g.preset_nav_open || g.settings_open {
            out.extend(DPAD);
            out.extend(FACE);
            out.extend(TRIGGERS);
            out.extend(BUMPERS);
            return out;
        }
        // In a widget, or setting a device card's value: the D-pad steps and adjusts, the face
        // buttons confirm, go back, fine-tune and reset, the triggers back out or add and
        // remove (a curve's dots, Touch Zones' lines, a card list's filter, JSM's tabs).
        if g.edit_level != L::Widget || g.left_edit.is_some() {
            out.extend(DPAD);
            out.extend(FACE);
            out.extend(TRIGGERS);
        }
        // The bumpers: a card list and Touch Zones' levels jump with them, a JSM editor pinned
        // by itself picks its pane.
        if matches!(g.edit_level, L::RemapScroll | L::RemapCard | L::RemapMove | L::TzLines | L::TzGrab | L::TzCards)
            || self.nav_jsm_takes_bumpers()
        {
            out.extend(BUMPERS);
        }
        // Select and Start, where the widget takes them for itself.
        out.extend(self.nav_claimed_buttons().iter().copied());
        if g.edit_level == L::Widget {
            // A card widget selected cycles its filter with the triggers.
            if self.nav_driving_outer_id().is_some_and(|o| matches!(self.nav_selected_kind(o), NavWidgetKind::Remapper)) {
                out.extend(TRIGGERS);
            }
            // A device card with a gyro calibrates it on West.
            if g.left_gyro_card.is_some() {
                out.push("btn_west");
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Does the widget being edited take this button for itself?
    pub(crate) fn nav_widget_claims(&self, pin: &str) -> bool {
        self.nav_claimed_buttons().contains(&pin)
    }

    /// The focused JSM fader, when the Tune pane has one focused: its key.
    fn nav_focused_jsm_key(&self, outer_id: egui_snarl::NodeId) -> Option<String> {
        match self.nav_element_fields(outer_id).get(self.gamepad_nav.field_index)?.field.clone() {
            NavField::JsmValue { name } => Some(name),
            _ => None,
        }
    }

    /// The JSM fader Select would split or join, by its key, where one is focused: a fader -
    /// pinned by itself, or a stop of a module pinned whole - walked onto or entered, or the
    /// fader focused in the Tune pane of an editor pinned by itself, being edited.
    fn nav_jsm_pair_key(&self, outer_id: egui_snarl::NodeId) -> Option<String> {
        use crate::gamepad_nav::{EditLevel, JsmPane};
        let (mid, elem) = self.nav_selected_element(outer_id)?;
        if mid != "module.jsm" {
            return None;
        }
        let level = self.gamepad_nav.edit_level;
        if let Some(key) = crate::canvas::viewer::jsm_knob_name_of(&elem) {
            return matches!(level, EditLevel::Widget | EditLevel::Editing).then(|| key.to_string());
        }
        let tune = elem == "editor"
            && level == EditLevel::Editing
            && self.gamepad_nav.jsm_pane == JsmPane::Tune
            && !self.nav_on_widget_part(outer_id);
        if !tune {
            return None;
        }
        self.nav_focused_jsm_key(outer_id)
    }

    /// Select on a focused JSM fader whose setting takes a pair: split it or join it, before
    /// anything else reads Select - the app's Alt-Tab stands aside for it
    /// (`nav_claimed_buttons`). True when it did.
    pub(crate) fn nav_jsm_pair_select(&mut self, ctx: &egui::Context, outer_id: egui_snarl::NodeId, nav: &crate::gamepad_nav::NavInput) -> bool {
        if !nav.is_rising("btn_back") || self.nav_jsm_pair_action().is_none() {
            return false;
        }
        self.nav_toggle_jsm_pair(ctx, outer_id);
        true
    }

    /// What Select would do to the focused fader — "Split" or "Join" — or `None`
    /// when its setting has no pair form (so the legend only offers it where it
    /// does something).
    pub(crate) fn nav_jsm_pair_action(&self) -> Option<&'static str> {
        let outer = self.nav_driving_outer_id()?;
        let key = self.nav_jsm_pair_key(outer)?;
        let k = self.nav_jsm_knobs(outer).into_iter().find(|k| k.key() == key)?;
        if !flexinput_engine::eval::jsm_pairable(&k.name) {
            return None;
        }
        Some(if k.part.is_none() { "Split" } else { "Join" })
    }

    /// Select on a focused fader: split its setting into two faders, or join a
    /// pair back into one, then keep focus on the setting's first fader.
    fn nav_toggle_jsm_pair(&mut self, ctx: &egui::Context, outer_id: egui_snarl::NodeId) {
        let Some(key) = self.nav_jsm_pair_key(outer_id) else { return };
        let fader_stop = self.nav_on_widget_part(outer_id)
            && self.nav_selected_element(outer_id).is_some_and(|(_, e)| crate::canvas::viewer::jsm_knob_name_of(&e).is_some());
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return };
        let focus = {
            let canvas = &mut self.tabs[self.active_tab].canvas;
            let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id)
            else {
                return;
            };
            let Some(node) = sp.get_node_mut(inner) else { return };
            crate::canvas::viewer::jsm_nav_toggle_pair(node, &key)
        };
        let Some(focus) = focus else { return };
        // A fader of a module pinned whole is a stop of its own, named by its key: the walk
        // goes on from the setting's first fader, which exists split or joined.
        if fader_stop {
            self.gamepad_nav.module_part = Some(crate::canvas::viewer::jsm_knob_element_id(&focus));
        }
        // The field list just changed length under the cursor: land on the
        // setting's first fader, which exists either way.
        if let Some(i) = self.nav_element_fields(outer_id).iter().position(
            |d| matches!(&d.field, NavField::JsmValue { name } if *name == focus),
        ) {
            self.gamepad_nav.field_index = i;
        }
        // A direct write into the tab's embedded copy (the edit's undo entry is
        // the widget session's, committed on exit): bump the generation so an
        // open sub-patch editor re-pulls instead of writing back stale.
        let canvas = &mut self.tabs[self.active_tab].canvas;
        canvas.mutation_gen = canvas.mutation_gen.wrapping_add(1);
        ctx.request_repaint();
    }

    /// Nudge one JSM setting by a fraction of its range. Unlike every other nav
    /// field this writes the config TEXT, since that is where the value lives.
    pub(crate) fn nav_adjust_jsm_knob(&mut self, outer_id: egui_snarl::NodeId,
        inner: egui_snarl::NodeId, name: &str, delta: f32)
    {
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id) else { return; };
        if let Some(node) = sp.get_node_mut(inner) {
            crate::canvas::viewer::jsm_nav_nudge_knob(node, name, delta);
        }
    }

    pub(crate) fn set_subpatch_param_f32(&mut self, outer_id: egui_snarl::NodeId,
        inner: egui_snarl::NodeId, key: &str, val: f32)
    {
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id) else { return; };
        if let Some(node) = sp.get_node_mut(inner) {
            node.params.insert(key.to_string(), serde_json::Value::from(val as f64));
        }
    }
    /// Store an integer-valued param as a JSON integer (renderers that read with
    /// `as_i64()` ignore a JSON float).
    pub(crate) fn set_subpatch_param_i64(&mut self, outer_id: egui_snarl::NodeId,
        inner: egui_snarl::NodeId, key: &str, val: i64)
    {
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id) else { return; };
        if let Some(node) = sp.get_node_mut(inner) {
            node.params.insert(key.to_string(), serde_json::Value::from(val));
        }
    }

    /// Open or close the selected dropdown's pinned popup (the real options
    /// list), matching the click-to-toggle popup the renderer manages in egui
    /// memory under `("dropdown_pinned_popup", inner_id.0)`.
    pub(crate) fn nav_set_dropdown_popup(&self, ctx: &egui::Context, outer_id: egui_snarl::NodeId, open: bool) {
        if !matches!(self.nav_selected_module_id(outer_id).as_deref(), Some("module.dropdown")) {
            return;
        }
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return; };
        let popup_id = egui::Id::new(("dropdown_pinned_popup", inner.0));
        let is_open = egui::Popup::is_id_open(ctx, popup_id);
        if open && !is_open { egui::Popup::open_id(ctx, popup_id); }
        else if !open && is_open { egui::Popup::close_id(ctx, popup_id); }
    }

    /// Cycle the selected dropdown by `dir` (+1/-1), wrapping. No-op otherwise.
    pub(crate) fn nav_cycle_dropdown(&mut self, outer_id: egui_snarl::NodeId, dir: i32) {
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return; };
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id) else { return; };
        let Some(node) = sp.get_node_mut(inner) else { return; };
        if node.module_id != "module.dropdown" { return; }
        let n = node.params.get("options").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
        if n == 0 { return; }
        let cur = node.params.get("selected_index").and_then(|v| v.as_u64()).unwrap_or(0) as i32;
        let next = (cur + dir).rem_euclid(n as i32);
        node.params.insert("selected_index".to_string(), serde_json::Value::from(next as u64));
    }

    /// Toggle the selected switch's `active` state. Returns true if a switch was
    /// toggled (so the caller can record undo).
    pub(crate) fn nav_toggle_switch(&mut self, outer_id: egui_snarl::NodeId) -> bool {
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return false; };
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id) else { return false; };
        let Some(node) = sp.get_node_mut(inner) else { return false; };
        if node.module_id != "module.switch" { return false; }
        // Current state must come from the engine's last emitted value when
        // present (it reconciles UI clicks with direct/latch inputs); the
        // persisted `active` is only a fallback. Toggling the stale param alone
        // gets overwritten by `last_out` next frame, so we also bump the
        // `ui_toggle_seq` the engine watches — exactly like a mouse click
        // (`switch_handle_click`).
        let cur = match node.extra.last_out.first() {
            Some(Some(Signal::Bool(b))) => *b,
            _ => node.params.get("active").and_then(|v| v.as_bool()).unwrap_or(false),
        };
        let seq = node.params.get("ui_toggle_seq").and_then(|v| v.as_u64()).unwrap_or(0);
        node.params.insert("ui_toggle_seq".to_string(), serde_json::Value::from(seq.wrapping_add(1)));
        node.params.insert("active".to_string(), serde_json::Value::Bool(!cur));
        true
    }


    /// Reset the selected widget's value to its default (0.0 for knob/constant;
    /// the descriptor default for generic numeric widgets).
    pub(crate) fn nav_reset_selected(&mut self, outer_id: egui_snarl::NodeId) {
        // A JSM setting pinned on its own: back to what it was before tuning.
        if let Some(name) = self
            .nav_selected_element(outer_id)
            .and_then(|(m, e)| (m == "module.jsm")
                .then(|| crate::canvas::viewer::jsm_knob_name_of(&e).map(str::to_string))
                .flatten())
        {
            if let Some(inner) = self.nav_selected_inner_node(outer_id) {
                self.nav_restore_jsm_baseline(outer_id, inner, &name);
            }
            return;
        }
        if let Some(spec) = self.nav_value_param(outer_id) {
            if let Some(inner) = self.nav_selected_inner_node(outer_id) {
                self.set_subpatch_param_f32(outer_id, inner, spec.key, spec.default);
            }
            return;
        }
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return; };
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id) else { return; };
        let Some(node) = sp.get_node_mut(inner) else { return; };
        if matches!(node.module_id.as_str(), "module.knob" | "module.constant") {
            node.params.insert("value".to_string(), serde_json::Value::from(0.0f64));
        }
    }
}

#[cfg(test)]
mod nav_axis_tests {
    use crate::app::FlexInputApp;
    use eframe::egui;

    fn clear(x: f32, y: f32, column: bool) -> bool {
        FlexInputApp::nav_axis_is_clear_for_test(egui::vec2(x, y), column)
    }

    // The bug this exists to stop: adjusting one setting with a stick held a few
    // degrees off the horizontal also counted as a step DOWN the list, so focus
    // slipped to the next setting and kept editing that one — with nothing on
    // screen to say it had happened until the config was wrong.
    // A thumb scrolling down the faders leaks a little sideways; that leak must
    // not edit. Past the deadzone the edit starts from zero, not with a jump.
    #[test]
    fn sideways_leak_under_a_fifth_edits_nothing() {
        let e = FlexInputApp::nav_edit_axis_for_test;
        assert_eq!(e(0.0), 0.0);
        assert_eq!(e(0.19), 0.0);
        assert_eq!(e(-0.19), 0.0);
        assert!(e(0.21) > 0.0 && e(0.21) < 0.05, "starts from zero: {}", e(0.21));
        assert!((e(1.0) - 1.0).abs() < 1e-6 && (e(-1.0) + 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_stick_held_near_a_diagonal_does_not_walk_the_list() {
        // A column (the JSM editor): up/down walks, so Y must dominate.
        assert!(clear(0.0, 1.0, true), "straight down the list");
        assert!(clear(0.2, 0.95, true), "a slight lean still means down");
        assert!(!clear(0.75, 0.66, true), "a diagonal does not");
        assert!(!clear(1.0, 0.0, true), "and sideways certainly does not");

        // A row (every other multi-field element): left/right walks, so X must.
        assert!(clear(1.0, 0.0, false));
        assert!(!clear(0.66, 0.75, false));

        // Below the engage threshold the direction came from the dpad, which is
        // unambiguous — gating it there would make the dpad feel broken.
        assert!(clear(0.0, 0.0, true), "the dpad");
        assert!(clear(0.1, 0.1, true), "a barely-touched stick is the dpad's case");
        // Past the 20% engage a small push is a real one, and held on the
        // diagonal it still doesn't walk.
        assert!(!clear(0.3, 0.3, true), "a small diagonal push");
    }

    // A strip that scrolls publishes each row clipped to the band on screen, so a
    // row scrolled out comes back empty. Ringing that drew a highlight lying
    // across the container's edge, pointing at a control nobody could see.
    #[test]
    fn a_field_scrolled_out_of_view_gets_no_highlight_ring() {
        let band = egui::Rect::from_min_size(egui::pos2(0.0, 100.0), egui::vec2(200.0, 80.0));
        let row_at = |y: f32| {
            egui::Rect::from_min_size(egui::pos2(0.0, y), egui::vec2(200.0, 24.0)).intersect(band)
        };
        let worth = FlexInputApp::nav_ring_is_worth_drawing;

        assert!(worth(&row_at(120.0)), "a row inside the band rings");
        assert!(worth(&row_at(96.0)), "and one straddling the edge still does");
        assert!(!worth(&row_at(20.0)), "one scrolled off the top does not");
        assert!(!worth(&row_at(400.0)), "nor one below the fold");
        // Exactly flush with the edge is nothing to ring either.
        assert!(!worth(&row_at(76.0)), "a row ending on the band's top edge");
    }
}

#[cfg(test)]
mod jsm_tab_cycle_tests {
    use super::next_config_tab;

    /// Cycling the editor's config tabs wraps, and a config with one tab doesn't
    /// move — the triggers only mean something when there is somewhere to go.
    #[test]
    fn config_tabs_cycle_round_and_stay_put_when_there_is_one() {
        assert_eq!(next_config_tab(0, 1, 3), 1);
        assert_eq!(next_config_tab(2, 1, 3), 0, "past the last is the first");
        assert_eq!(next_config_tab(0, -1, 3), 2, "and before the first is the last");
        assert_eq!(next_config_tab(1, -1, 3), 0);
        assert_eq!(next_config_tab(0, 1, 1), 0, "one tab has nowhere to go");
        assert_eq!(next_config_tab(0, -1, 0), 0, "nor has none");
        // A stored index past the end (a tab was deleted) comes back in range
        // rather than staying out of it.
        assert_eq!(next_config_tab(9, 0, 1), 0);
        assert_eq!(next_config_tab(9, 1, 3), 1, "wrapped into range");
    }
}

/// The Out end a curve's In range end is linked to, or the other way round:
/// the plain ranges and both motion views' (see `MotionUnit::view_axes`).
fn range_counterpart(key: &str) -> Option<&'static str> {
    const PAIRS: &[(&str, &str)] = &[
        ("in_min", "out_min"), ("in_max", "out_max"),
        ("gyro_view_in_min", "gyro_view_out_min"), ("gyro_view_in_max", "gyro_view_out_max"),
        ("accel_view_in_min", "accel_view_out_min"), ("accel_view_in_max", "accel_view_out_max"),
    ];
    PAIRS.iter().find_map(|&(a, b)| if key == a { Some(b) } else if key == b { Some(a) } else { None })
}

#[cfg(test)]
mod field_hud_tests {
    use super::*;

    /// The pill names the focused field just above its widget — and when the
    /// widget's top has scrolled out of the body, it stays at the top of the body
    /// rather than out over the preset bar. Nothing of it, or the field's ring,
    /// paints outside the body.
    #[test]
    fn the_field_hud_stays_inside_the_body() {
        let ctx = egui::Context::default();
        let outer = egui_snarl::NodeId(3);
        let view = egui::Rect::from_min_max(egui::pos2(100.0, 150.0), egui::pos2(500.0, 450.0));
        for (item_top, field_top) in [(300.0, 320.0), (60.0, 140.0)] {
            let item = egui::Rect::from_min_size(egui::pos2(150.0, item_top), egui::vec2(200.0, 400.0));
            let field = egui::Rect::from_min_size(egui::pos2(160.0, field_top), egui::vec2(80.0, 20.0));
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                let pass = ctx.cumulative_pass_nr();
                ctx.data_mut(|d| {
                    d.insert_temp(field_hud_req_id(outer), FieldHudReq {
                        pass, inner: 7, element: "value".into(), idx: 0, label: "Gain = 1.000".into(),
                    });
                    d.insert_temp(egui::Id::new(("gp_nav_field_rects", 7_usize, "value".to_string())),
                        (pass, vec![field]));
                });
                draw_requested_field_hud(ctx, outer, item, egui::LayerId::background(), view);
            });
            let painted: Vec<egui::Rect> = out.shapes.iter()
                .map(|s| s.shape.visual_bounding_rect().intersect(s.clip_rect))
                .filter(|r| r.is_positive())
                .collect();
            let pill_fill = egui::Color32::from_rgba_unmultiplied(20, 20, 24, 230);
            let pill = out.shapes.iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill == pill_fill => Some(r.rect),
                    _ => None,
                })
                .expect("the pill painted");
            for r in &painted {
                assert!(view.expand(0.5).contains_rect(*r), "item at {item_top}: {r:?} outside the body {view:?}");
            }
            if item_top > view.top() {
                assert!(pill.bottom() <= item.top(), "the pill isn't above its widget: {pill:?}");
            } else {
                assert!(pill.top() >= view.top(), "the pill left the body: {pill:?}");
            }
        }
    }
}

/// What a field in the gamepad's tables does, by module and param: the tooltip a Style 2 pin
/// gives the control it draws for it (`pin_style2::render_fields`). The words are the module
/// body's own where it has them. A field with none here shows its label.
pub(crate) fn field_hint(module_id: &str, key: &str) -> Option<&'static str> {
    use crate::canvas::viewer::stick_rotation as sr;
    Some(match (module_id, key) {
        ("generator.envelope", "timebase") => "The unit the envelope's time is given in: milliseconds, seconds, or as a rate in hertz.",
        ("generator.envelope", "time_mul") => "How long one pass through the envelope takes, in the unit chosen beside it.",
        ("generator.envelope", "hold") => "Hold: run to the sustain point and hold there while the trigger is held.",
        ("generator.envelope", "bounce") => "Bounce: forward while held, back to the start on release.",
        ("generator.envelope", "loop") => "Loop: repeat the active segment while the trigger is held.",
        ("generator.envelope", "sustain") => "Where along the curve Hold waits while the trigger is held.",
        (_, "grid_x") => "Grid divisions across the input (or time). A dragged point settles on one when Snap is on.",
        (_, "grid_y") => "Grid divisions across the output (or value).",
        (_, "snap") => "Snap: dragged points settle on the nearest grid intersection.",
        (_, "show_grid") => "Show the grid behind the curve.",
        (_, "show_grid_labels") => "Show value labels on the grid lines.",
        (_, "show_scaled_grid") => "The grid lines follow the Log/Exp scale instead of standing evenly.",
        ("generator.oscillator", "freq_param") => "How fast the wave repeats, in the unit next to it.",
        ("generator.oscillator", "phase_param") => "Where in the cycle the wave starts, as a fraction of a turn.",
        ("generator.oscillator", "shape") => "The wave's shape: sine, triangle, saw or square.",
        ("logic.counter", "mode") => "What the count does at its ends. Loop: past the max, start again at the min. Limit: stop at the min and max. Bounce: turn around at them. Unlimited: count on past the max.",
        ("logic.counter", "normalized") => "Put out the count across min..max as 0..1, instead of the count itself.",
        ("logic.counter", "step_param") => "How far each step moves the count.",
        ("logic.counter", "min_param") => "The lowest the count goes.",
        ("logic.counter", "max_param") => "The highest the count goes (not used when Unlimited).",
        ("logic.delay", "mode") => "On: turning on waits the delay, turning off is immediate.\nOff: turning off waits the delay, turning on is immediate.",
        ("logic.delay", "time") => "How long the change waits, in the unit chosen beside it.",
        ("math.negate", "unipolar") => "Sign: out = -in.\nRange: mirror the value inside 0..max instead of flipping its sign.",
        ("math.negate", "unipolar_max") => "The top of the range the value is mirrored inside.",
        ("math.quantize", "factor") => "Steps per unit: 1 = integers, 2 = halves, 4 = quarters.",
        ("math.quantize", "mode") => "Rounding: round to the nearest step, floor down to the step below, ceil up to the step above, trunc toward zero.",
        ("module.sample_hold", "mode") => "Sample: each 0->1 on Trig takes In into Out and holds it until the next one.\nHold: Out follows In, and freezes for as long as Gate is 1.",
        ("module.vec_to_deflection", "degrees") => "The Angle output in degrees (0..360°, wrapping) instead of as a fraction of a full turn (0..1).",
        ("module.average", "window_ms") => "How much of the recent signal the average runs over.",
        ("module.average", "spike_mad") => "Outlier threshold in median absolute deviations: a reading further from the middle than this is dropped. 0 = off; try 3.0 to start.",
        ("module.dc_filter", "window_ms") => "How slowly a change has to move to count as offset rather than signal.",
        ("module.dc_filter", "decay_ms") => "How quickly the filter settles after a real change goes through it.",
        ("module.delay", "delay_ms") => "How long every channel is delayed by.",
        ("module.twoway_response_curve", "hysteresis_pct") => "Band the input must come back by before the lane flips (shaded on the graph). Input noise smaller than this never moves the output, with no lag in the direction of travel.",
        ("module.twoway_response_curve", "hyst_dir") => "Which flips the band guards: both, only the press (Down to Up), or only the release (Up to Down).",
        ("module.twoway_response_curve", "hyst_start_up") => "Start on Up: at rest the input sits on the Up curve, so a pull from rest follows it from the first sample with no band to clear.",
        ("module.twoway_response_curve", "interp_ms") => "How long the output takes to cross from one curve to the other when the input turns round.",
        ("module.twoway_response_curve", "peak_hold_ms") => "Keep a curve peak up for at least this long (0 = off): a fast pull can step right over a narrow peak between two reports.",
        ("module.twoway_response_curve", "peak_hold_dir") => "Which curves the peak hold holds on: both, the press (Up curve) only, or the release (Down curve) only.",
        ("module.twoway_response_curve", "active_lane") => "Which curve the graph edits: Up (the input rising) or Down (falling).",
        ("module.stick_rotation", "rot_stick") => "Which stick the gyro turns.",
        ("module.stick_rotation", "rot_mode") => "What counts as turning: Yaw, the pad's own vertical; World, the turn about gravity, however the pad is held.",
        ("module.stick_rotation", "rot_takeover") => sr::TAKEOVER_TIP,
        ("module.stick_rotation", "rot_takeover_dps") => sr::TAKEOVER_SPEED_TIP,
        ("module.stick_rotation", "rot_outer") => sr::OUTER_TIP,
        ("module.stick_rotation", "rot_relative") => "Relative: the gyro's turn folds back to your thumb's direction once the pad stops; off, it stays until the stick comes back to centre.",
        ("module.stick_rotation", "rot_return_ms") => sr::RETURN_TIP,
        ("module.stick_rotation", "rot_sens") => sr::SENS_TIP,
        ("module.stick_rotation", "rot_invert") => sr::INVERT_TIP,
        ("module.stick_rotation", "rot_deadzone") => sr::DEADZONE_TIP,
        ("module.stick_rotation", "rot_smooth_ms") => sr::SMOOTH_TIP,
        ("processing.gyro_3dof", "family") => "The mode: how the pad's turns become the X and Y outputs. Each mode's tooltip on the module says what it reads.",
        ("processing.gyro_3dof", "steering_exclude_y") => "Suppress the Y steering output (keeps Y at 0): for a wheel, where pitching the pad shouldn't move Y.",
        ("processing.gyro_3dof", "recenter_strength") => "Keeps the wheel centred where Reset put it, from gravity, this fast per second. Pitch+Yaw sees the wheel with the pad held upright, Pitch+Roll with it held flat; the other modes turn about gravity itself, which it can't see. 0 is off.",
        ("processing.gyro_3dof", "reset_ease_in") => "How long a Reset takes to bring steering back to 0, in seconds.",
        ("processing.gyro_3dof", "lean_threshold") => "How far the pad has to lean, as a share of on its side, for the Lean! output to fire.",
        ("processing.gyro_3dof", "roll_contribution") => crate::canvas::viewer::gyro_body::GYRO_ROLL_MIX_TIP,
        ("processing.gyro_3dof", "hold_pitch") => "The neutral hold's pitch: how far the far edge is raised when the pad is held at rest. The 2D outputs and Lean measure from the hold.",
        ("processing.gyro_3dof", "hold_yaw") => "The neutral hold's yaw: how far the pad is turned when held at rest. The 2D outputs and Lean measure from the hold.",
        ("processing.gyro_3dof", "hold_roll") => "The neutral hold's roll: how far the pad is rolled when held at rest (lying on your side, say). The 2D outputs and Lean measure from the hold.",
        ("processing.gyro_3dof", "edge_mode") => crate::canvas::viewer::gyro_body::GYRO_EDGE_TIP,
        ("processing.gyro_3dof", "edge_x_only") => "Horizontal only: pitch neither counts toward the zone nor turns the camera.",
        ("processing.gyro_3dof", "edge_zone_deg") => "Where the edge starts, from neutral. Pure gyro inside.",
        ("processing.gyro_3dof", "edge_blend_deg") => "Degrees past the zone over which momentum and the gyro hand-off ease in (0 = all at once).",
        ("processing.gyro_3dof", "edge_gyro_keep") => "The gyro's own aim left once past the blend: 100% keeps it (the edge only adds), 0% hands over to the edge entirely, like a stick.",
        ("processing.gyro_3dof", "edge_ramp_deg") => "Degrees past the zone where Ramp reaches max, eased in (0 = full speed as soon as you leave it).",
        ("processing.gyro_3dof", "edge_max_dps") => "Ramp's top speed, as a gyro turn rate: downstream sensitivity scales it like the gyro.",
        ("processing.gyro_3dof", "edge_momentum") => "Share of the turn-out speed kept as the camera's floor (1 = carries on as fast as the pad was turning).",
        ("processing.gyro_3dof", "edge_decay_s") => "How long momentum takes to fade, in seconds (0 = holds while you stay out).",
        ("processing.gyro_3dof", "orient_source") => "Where the Orientation output's pose comes from: Auto, the pad's own when it fuses one and this module's otherwise; Computed, always this module's; Device, only the pad's own.",
        ("processing.gyro_3dof", "inv_yaw") => "Turn the yaw the other way, for the outputs and the pose.",
        ("processing.gyro_3dof", "inv_pitch") => "Turn the pitch the other way, for the outputs and the pose.",
        ("processing.gyro_3dof", "inv_roll") => "Turn the roll the other way, for the outputs and the pose.",
        ("processing.gyro_3dof", "inv_accel_x") => "Read the accelerometer's forward axis the other way, for a pad that reports it reversed.",
        ("processing.gyro_3dof", "inv_accel_y") => "Read the accelerometer's side axis the other way, for a pad that reports it reversed.",
        ("processing.gyro_3dof", "inv_accel_z") => "Read the accelerometer's vertical axis the other way: held flat face up it should read +1 g.",
        ("processing.rws", "scale") => "Mouse Move (XY) output: mouse dots per degree of turn, or per 360° - the calibrated 1:1 ground truth.",
        ("processing.rws", "rws") => "Real World Scale: the sensitivity, as a multiple of the calibrated 1:1 turn. 1.0 = the camera turns as far as your hands do; 2.0 = twice as far.",
        ("processing.rws", "stick_out_dps") => "Right-Stick output: the game's camera turn rate at full deflection — and the rate Stick aim turns at, before its Aim ×.",
        ("processing.rws", "stick_aim_rws") => "Stick aim's own sensitivity, a multiple of the game's turn rate at full stick (independent of Real World Scale).",
        ("processing.rws", "gyro_scale") => "Map output: the pad's own gyro, scaled, for a game that aims with it.",
        ("processing.rws", "gyro_vh_ratio") => "Vertical sensitivity relative to horizontal, for the gyro (1.0 = equal; above 1 looks up and down faster).",
        ("processing.rws", "stick_vh_ratio") => "Vertical sensitivity relative to horizontal, for the stick sources (1.0 = equal; above 1 looks up and down faster).",
        _ => return None,
    })
}

/// (module id, element) of a sub-patch layout's item `idx`, as the gamepad navigates it. An
/// AutoMap curve navigates as the plain curve it runs, as the config overlay's selection does
/// (`nav_config_override`): under its own id its rows had no fields, so on a layout the pad
/// reached its graph and none of its rows.
/// One stop of a module pinned whole: the part its body offers (a graph, a row), the field in
/// it where the walk stops on a row's fields one by one, and where it is on the screen.
pub(crate) type WidgetStop = (String, Option<usize>, egui::Rect);

/// One stop of the Easy body's walk: the item, and on a module pinned whole the part and field
/// (`WidgetStop`), and where it is on the screen.
pub(crate) type EasyStop = (usize, Option<String>, Option<usize>, egui::Rect);

pub(crate) fn sp_item_element(sp: &crate::canvas::node::UiSubPatch, idx: usize) -> Option<(String, String)> {
    let crate::canvas::node::LayoutItem::Module(m) = sp.items.get(idx)? else { return None };
    let node = sp.snarl.get_node(egui_snarl::NodeId(m.inner_node_id))?;
    Some((crate::canvas::viewer::curve_ui_module_id(node).to_string(), m.element_id.clone()))
}

#[cfg(test)]
mod sp_item_tests {
    // Every row a Two-way curve pins is something the pad can edit, the AutoMap one's too:
    // the rows of an AutoMap Two-way on a layout couldn't be entered, while the same rows on
    // the config overlay could.
    #[test]
    fn an_automap_curves_pinned_rows_have_fields_on_a_layout() {
        for module in ["module.twoway_response_curve", "module.automap_twoway_response_curve", "module.automap_response_curve"] {
            let desc = flexinput_modules::all_modules()
                .into_iter()
                .map(|r| r.descriptor)
                .find(|d| d.id == module)
                .expect("registered");
            let mut sp = crate::canvas::node::UiSubPatch::default();
            let inner = sp.snarl.insert_node(egui::Pos2::ZERO, crate::canvas::node::NodeData::from(&desc));
            let rows: &[&str] = if module.contains("twoway") {
                &["scale_row", "range_row", "grid_row", "grid_options_row", "hyst_row", "interp_row", "lane_toggle"]
            } else {
                &["scale_row", "range_row", "grid_row", "grid_options_row"]
            };
            for (i, row) in rows.iter().enumerate() {
                let pin: crate::canvas::node::ExposedModule = serde_json::from_str(&format!(
                    r#"{{"inner_node_id":{},"element_id":"{row}","pos":[0,{}],"size":[200,20]}}"#,
                    inner.0,
                    24 * i,
                ))
                .expect("a pin");
                sp.items.push(crate::canvas::node::LayoutItem::Module(pin));
                let (mid, elem) = super::sp_item_element(&sp, i).expect("a module item");
                let node = sp.snarl.get_node(inner);
                assert!(
                    !super::element_fields(&mid, &elem, node).is_empty(),
                    "{module}'s {row} has nothing for the pad (navigated as {mid})",
                );
                assert!(crate::app::FlexInputApp::elem_is_nav_target(&mid, &elem), "{module}'s {row} isn't a target");
            }
        }
    }
}

/// Every (module, element) pair `element_fields` answers with fields, in one
/// list. A mirror of its arms (like `elem_has_fields` is): generated from them,
/// so a param's table default can be looked up by module and param alone.
pub(crate) const NAV_FIELD_ELEMENTS: &[(&str, &[&str])] = &[
    ("display.oscilloscope", &["controls", "grid_row"]),
    ("display.trigscope", &["controls", "grid_row"]),
    ("generator.envelope", &["grid_options_row", "grid_row", "mode_row", "sustain_row", "time_row"]),
    ("generator.oscillator", &["freq", "phase", "shape"]),
    ("logic.counter", &["min_max", "mode", "range_mode", "step"]),
    ("logic.delay", &["mode", "time"]),
    ("logic.has_changed", &["hysteresis"]),
    ("math.negate", &["unipolar"]),
    ("math.quantize", &["factor", "mode"]),
    ("module.area_mapper", &["analog", "border", "layers", "options", "press"]),
    ("module.audio_stream_haptics", &["asth_amplitude", "asth_balance", "asth_bands_row", "asth_crossover", "asth_mode_row", "asth_pads_row", "asth_release", "asth_rumble_mix", "asth_swap_row", "asth_volume"]),
    ("module.average", &["samples", "spike_mad"]),
    ("module.dc_filter", &["decay_ms", "window_ms"]),
    ("module.delay", &["ms"]),
    ("module.menu", &["options"]),
    ("module.response_curve", &["grid_options_row", "grid_row", "range_row", "scale_row"]),
    ("module.sample_hold", &["mode"]),
    ("module.selector", &["min_max", "mode", "range_mode", "step"]),
    ("module.stick_rotation", &["deadzone", "field", "hold", "options", "sens", "stabilise", "takeover"]),
    ("module.twoway_response_curve", &["grid_options_row", "grid_row", "hyst_row", "interp_row", "lane_toggle", "range_row", "scale_row"]),
    ("module.vec_reshape", &["grid_row", "options_row", "range_row", "target_row"]),
    ("module.vec_response_curve", &["grid_options_row", "grid_row", "range_row", "scale_row"]),
    ("module.vec_to_deflection", &["angle_unit"]),
    ("processing.gyro_3dof", &["accel_invert", "edge_turn", "gyro_invert", "hold_offset", "lean_threshold", "mode", "orient_drift", "orient_recenter", "orient_scale", "orient_source", "pointer_mode", "roll_mix", "steering_mode", "steering_opts"]),
    ("processing.rws", &["field", "flick", "flick_aim", "flick_feel", "flick_opts", "flick_route", "flick_speed", "flick_view", "flick_zone", "gyro_scale", "measure", "rws", "scale", "stick_dps", "style", "suppress", "vh"]),
];

/// The fields of a pinned element, as the gamepad walks them and a Style 2 pin draws them
/// (`pin_style2::render_fields`): label, param, range and step, in order - some depending on
/// the node's params (a setting shown only while another is on). Empty for elements with no
/// such fields.
pub(crate) fn element_fields(mid: &str, elem: &str, node: Option<&NodeData>) -> Vec<NavFieldDef> {
    use NavField::*;
    use NavStep::{Decade, Fixed, FixedScaled, Linear};
    let param_str = |n: &NodeData, k: &str| n.params.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let param_bool = |n: &NodeData, k: &str| n.params.get(k).and_then(|v| v.as_bool());
        // Gyro axis options (family, axis) for the pointer/steering mode rows: four cells,
        // Player's and World's standing for whichever of their sub-modes is in use, as the
        // body draws them (`gyro_body::gyro_mode_cells`).
        macro_rules! gyro_cells {
            ($fam:literal, $p:literal, $pl:literal, $w:literal, $wl:literal) => {
                &[("Pitch+Yaw", $fam, "pitch_yaw"), ("Pitch+Roll", $fam, "pitch_roll"), ($pl, $fam, $p), ($wl, $fam, $w)]
            };
        }
        const GYRO_PTR: &[(&str, &str, &str)] = gyro_cells!("pointer", "player", "Player", "world", "World");
        const GYRO_PTR_JASON: &[(&str, &str, &str)] = gyro_cells!("pointer", "jason", "Jason", "world", "World");
        const GYRO_PTR_ORIENT: &[(&str, &str, &str)] = gyro_cells!("pointer", "player", "Player", "orient", "Orient");
        const GYRO_STEER: &[(&str, &str, &str)] = gyro_cells!("steering", "player", "Player", "world", "World");
        const GYRO_STEER_JASON: &[(&str, &str, &str)] = gyro_cells!("steering", "jason", "Jason", "world", "World");
        const GYRO_STEER_ORIENT: &[(&str, &str, &str)] = gyro_cells!("steering", "player", "Player", "orient", "Orient");
        // Player's and World's sub-modes, picked where Pitch+Yaw has its roll mix.
        const GYRO_SUB_PTR_PLAYER: &[(&str, &str, &str)] = &[("Player", "pointer", "player"), ("Jason", "pointer", "jason")];
        const GYRO_SUB_PTR_WORLD: &[(&str, &str, &str)] = &[("World", "pointer", "world"), ("Orient", "pointer", "orient")];
        const GYRO_SUB_STEER_PLAYER: &[(&str, &str, &str)] = &[("Player", "steering", "player"), ("Jason", "steering", "jason")];
        const GYRO_SUB_STEER_WORLD: &[(&str, &str, &str)] = &[("World", "steering", "world"), ("Orient", "steering", "orient")];
        let gyro_mode = || {
            node.map(crate::canvas::viewer::gyro_body::gyro_read_family_axis)
                .unwrap_or_else(|| ("pointer".into(), "pitch_yaw".into()))
        };
        let gyro_cells = |steering: bool| {
            let (_, axis) = gyro_mode();
            match (steering, axis.as_str()) {
                (false, "jason") => GYRO_PTR_JASON,
                (false, "orient") => GYRO_PTR_ORIENT,
                (false, _) => GYRO_PTR,
                (true, "jason") => GYRO_STEER_JASON,
                (true, "orient") => GYRO_STEER_ORIENT,
                (true, _) => GYRO_STEER,
            }
        };
        let v = |key, lo, hi, default, step| NavField::Value { key, lo, hi, default, step };
        macro_rules! f { ($l:expr, $field:expr) => { NavFieldDef { label: $l.into(), field: $field } }; }
        // RWS Mouse Scale steps in the unit the header shows it in: 1 dot/°
        // (fine 0.1), or 100 dots/360° (fine 10).
        let rws_scale_step = || {
            let per_360 = node.and_then(|n| n.params.get("scale_unit").and_then(|v| v.as_str())) == Some("360");
            if per_360 { FixedScaled { coarse: 100.0, factor: 360.0 } } else { Fixed(1.0) }
        };
        // An AutoMap curve on a motion sensor: its range row is the graph's
        // view of the sensor, in °/s or G (see `MotionUnit`).
        if elem == "range_row" {
            let axes = node.and_then(|node| Some(crate::canvas::viewer::MotionUnit::of(node)?.view_axes(node)));
            if let Some([i, o]) = axes {
                let row = |name: &str, a: crate::canvas::viewer::ViewAxis, end: usize, d: f32| {
                    f!(format!("{name}{}", a.suffix), v(a.keys[end], -a.full_scale, a.full_scale, d, Fixed(a.step)))
                };
                return vec![
                    row("In↓", i, 0, -i.extent),
                    row("In↑", i, 1, i.extent),
                    row("Out↓", o, 0, -o.extent),
                    row("Out↑", o, 1, o.extent),
                ];
            }
        }
        match (mid, elem) {
            // ── single-field elements (also driven by the unified editor) ──
            ("module.delay", "ms")            => vec![f!("Delay", v("delay_ms",0.0,60_000.0,100.0,Decade))],
            ("module.average", "samples")     => vec![f!("Window", v("window_ms",0.5,5_000.0,5.0,Decade))],
            ("module.average", "spike_mad")   => vec![f!("Spike limit", v("spike_mad",0.0,20.0,0.0,Linear))],
            ("module.dc_filter", "window_ms") => vec![f!("Window", v("window_ms",10.0,60_000.0,500.0,Decade))],
            ("module.dc_filter", "decay_ms")  => vec![f!("Settle", v("decay_ms",10.0,60_000.0,200.0,Decade))],
            ("logic.delay", "time")           => vec![f!("Time", v("time",0.0,60_000.0,100.0,Decade))],
            ("logic.delay", "mode")           => vec![f!("Mode", Enum{key:"mode",opts:&["delay_true","delay_false"]})],
            ("module.sample_hold", "mode")    => vec![f!("Mode", Enum{key:"mode",opts:&["sample","hold"]})],
            // Steps in the unit its field reads in (see `HysteresisField`).
            ("logic.has_changed", "hysteresis") => {
                let Some(field) = node.map(crate::canvas::viewer::HysteresisField::of) else { return Vec::new() };
                let step = FixedScaled { coarse: field.nav_step, factor: field.scale };
                vec![f!(format!("Hysteresis {}", field.suffix.trim()), v("hysteresis_pct",0.0,100.0,0.0,step))]
            }
            ("generator.oscillator", "freq")  => vec![f!("Frequency", v("freq_param",0.01,200.0,1.0,Decade))],
            ("generator.oscillator", "phase") => vec![f!("Phase", v("phase_param",0.0,1.0,0.0,Linear))],
            ("generator.oscillator", "shape") => vec![f!("Shape", Enum{key:"shape",opts:&["sine","triangle","saw","square"]})],
            ("processing.gyro_3dof", "lean_threshold") => vec![f!("Lean threshold", v("lean_threshold",0.01,4.0,0.3,Linear))],
            // ── RWS Aim ──
            // The pinned ruler ("field") carries the full calibration control set
            // so it can be run AND stopped from the gamepad with only the ruler
            // pinned (mouse output is busy driving the game during calibration).
            // Fixed steps → clean stepping: coarse lands on integers, fine on the
            // 0.1 (or 1) grid. `scale` fine (0.1) matters for calibration; the
            // °/s fields step by 10 coarse / 1 fine (whole degrees per second).
            ("processing.rws", "scale") => vec![f!("Mouse Scale", v("scale",0.0,100_000.0,100.0,rws_scale_step()))],
            ("processing.rws", "rws")   => vec![f!("Real world scale", v("rws",0.01,50.0,1.0,Fixed(1.0)))],
            ("processing.rws", "stick_dps") => vec![f!("Stick speed", v("stick_out_dps",1.0,100_000.0,360.0,Fixed(10.0)))],
            ("processing.rws", "gyro_scale") => vec![f!("Gyro scale", v("gyro_scale",0.0,1000.0,1.0,Fixed(0.01)))],
            ("processing.rws", "vh") => vec![
                f!("Gyro V/H", v("gyro_vh_ratio",0.0,8.0,1.0,Fixed(0.1))),
                f!("Stick V/H", v("stick_vh_ratio",0.0,8.0,1.0,Fixed(0.1))),
            ],
            // Measure auto-cal. One nominal field so it classifies as MultiField
            // (South at the pin ENTERS it); the actual in-widget controls are
            // handled specially in `nav_drive_rws_measure` (◄► pick method, A
            // start / A finish, B back / B cancel) because South/East are far
            // clearer here than field-walking.
            ("processing.rws", "measure") => vec![
                f!("Auto-cal", Enum{key:"cal_measure",opts:&["off","pitch","yaw"]}),
            ],
            ("processing.rws", "field") => vec![
                f!("Mouse Scale", v("scale",0.0,100_000.0,100.0,rws_scale_step())),
                f!("Real world scale", v("rws",0.01,50.0,1.0,Fixed(1.0))),
            ],
            // FOV strictly whole degrees (Fixed(10) → 10 coarse / 1 fine).
            ("processing.rws", "style") => vec![
                f!("View", Enum{key:"field_mode",opts:&["ruler","room","both"]}),
                f!("FOV", v("field_fov",30.0,140.0,90.0,Fixed(10.0))),
                f!("BG", v("field_bg_alpha",0.0,1.0,0.0,Linear)),
                f!("Ticks°", v("field_tick_deg",5.0,90.0,15.0,Fixed(5.0))),
            ],
            // Field order = the rects `rws_flick_row` / `rws_flick_opts_row`
            // publish, so the glow lands on the field being edited.
            ("processing.rws", "flick") => vec![
                f!("Flick dz", v("flick_deadzone",0.1,0.99,0.85,Fixed(0.1))),
                f!("Smooth ms", v("flick_smooth_ms",0.0,500.0,100.0,Fixed(10.0))),
                f!("Stick aim", Toggle{key:"stick_aim_enabled"}),
                f!("Aim ×", v("stick_aim_rws",0.01,50.0,1.0,Fixed(0.1))),
            ],
            ("processing.rws", "flick_opts") => vec![
                f!("Stabilise ms", v("flick_stabilise_ms",0.0,300.0,0.0,Fixed(10.0))),
                f!("Fwd ±°", v("flick_fwd_dz_deg",0.0,90.0,0.0,Fixed(5.0))),
                f!("Flick out", Enum{key:"flick_output",opts:&["mouse","stick","both"]}),
            ],
            ("processing.rws", "flick_speed") => vec![
                f!("Flick speed gate", Toggle{key:"flick_slow_lock"}),
                f!("Flick within ms", v("flick_speed_ms",0.0,300.0,0.0,Fixed(10.0))),
            ],
            ("processing.rws", "suppress") => vec![
                f!("Suppress", Enum{key:"suppress_source",opts:&["off","full","deadzone"]}),
            ],
            // The rows round the flick circle, in the order they publish their rects.
            ("processing.rws", "flick_zone") => vec![
                f!("Flick zone", v("flick_deadzone",0.1,0.99,0.85,Fixed(0.1))),
                f!("Fwd ±° no snap", v("flick_fwd_dz_deg",0.0,90.0,0.0,Fixed(5.0))),
            ],
            ("processing.rws", "flick_aim") => vec![
                f!("Stick aim", Toggle{key:"stick_aim_enabled"}),
                f!("Aim ×", v("stick_aim_rws",0.01,50.0,1.0,Fixed(0.1))),
            ],
            ("processing.rws", "flick_feel") => vec![
                f!("Snap ms", v("flick_smooth_ms",0.0,500.0,100.0,Fixed(10.0))),
                f!("Stabilise ms", v("flick_stabilise_ms",0.0,300.0,0.0,Fixed(10.0))),
            ],
            ("processing.rws", "flick_route") => vec![
                f!("Flick stick", Enum{key:"flick_stick",opts:&["right_stick","left_stick","touch1_xy","touch2_xy"]}),
                f!("Flick out", Enum{key:"flick_output",opts:&["mouse","stick","both"]}),
                f!("Block stick", Enum{key:"suppress_source",opts:&["off","full","deadzone"]}),
            ],
            // The pinned flick circle carries every flick setting, so the flick can be
            // tuned from the pad with only the circle pinned.
            ("processing.rws", "flick_view") => vec![
                f!("Flick zone", v("flick_deadzone",0.1,0.99,0.85,Fixed(0.1))),
                f!("Fwd ±° no snap", v("flick_fwd_dz_deg",0.0,90.0,0.0,Fixed(5.0))),
                f!("Snap ms", v("flick_smooth_ms",0.0,500.0,100.0,Fixed(10.0))),
                f!("Stabilise ms", v("flick_stabilise_ms",0.0,300.0,0.0,Fixed(10.0))),
                f!("Stick aim", Toggle{key:"stick_aim_enabled"}),
                f!("Aim ×", v("stick_aim_rws",0.01,50.0,1.0,Fixed(0.1))),
                f!("Flick speed gate", Toggle{key:"flick_slow_lock"}),
                f!("Flick within ms", v("flick_speed_ms",0.0,300.0,0.0,Fixed(10.0))),
                f!("Flick stick", Enum{key:"flick_stick",opts:&["right_stick","left_stick","touch1_xy","touch2_xy"]}),
                f!("Flick out", Enum{key:"flick_output",opts:&["mouse","stick","both"]}),
                f!("Block stick", Enum{key:"suppress_source",opts:&["off","full","deadzone"]}),
            ],
            // ── Gyro to Stick Rotation ──
            // Each option lists its default first, so an untouched node shows it.
            // The pinned circle carries every setting, so it can be tuned from
            // the pad with nothing else pinned.
            ("module.stick_rotation", "options") => vec![
                f!("Stick", Enum{key:"rot_stick",opts:&["right_stick","left_stick"]}),
                f!("Turn", Enum{key:"rot_mode",opts:&["yaw","world"]}),
            ],
            ("module.stick_rotation", "sens") => vec![
                f!("Sensitivity", v("rot_sens",0.0,10.0,1.0,Fixed(0.1))),
                f!("Invert", Toggle{key:"rot_invert"}),
            ],
            ("module.stick_rotation", "hold") => vec![
                f!("Relative", Toggle{key:"rot_relative"}),
                f!("Return time", v("rot_return_ms",0.0,2000.0,250.0,Fixed(50.0))),
            ],
            ("module.stick_rotation", "takeover") => vec![
                f!("Takeover", Toggle{key:"rot_takeover"}),
                f!("Takes over above", v("rot_takeover_dps",0.0,120.0,10.0,Fixed(1.0))),
                f!("Outer zone", v("rot_outer",0.05,1.0,0.9,Fixed(0.05))),
            ],
            ("module.stick_rotation", "deadzone") => vec![f!("Deadzone", v("rot_deadzone",0.0,0.95,0.2,Fixed(0.05)))],
            ("module.stick_rotation", "stabilise") => vec![f!("Stabilise", v("rot_smooth_ms",0.0,500.0,0.0,Fixed(10.0)))],
            ("module.stick_rotation", "field") => vec![
                f!("Sensitivity", v("rot_sens",0.0,10.0,1.0,Fixed(0.1))),
                f!("Deadzone", v("rot_deadzone",0.0,0.95,0.2,Fixed(0.05))),
                f!("Stabilise", v("rot_smooth_ms",0.0,500.0,0.0,Fixed(10.0))),
                f!("Turn", Enum{key:"rot_mode",opts:&["yaw","world"]}),
                f!("Relative", Toggle{key:"rot_relative"}),
                f!("Return time", v("rot_return_ms",0.0,2000.0,250.0,Fixed(50.0))),
                f!("Takeover", Toggle{key:"rot_takeover"}),
                f!("Outer zone", v("rot_outer",0.05,1.0,0.9,Fixed(0.05))),
            ],
            // ── multi-field rows ──
            ("logic.counter", "mode") => vec![f!("Mode", Enum{key:"mode",opts:&["loop","limit","bounce","unlimited"]})],
            ("math.negate", "unipolar") => vec![
                f!("Unipolar", Toggle{key:"unipolar"}),
                f!("Max", v("unipolar_max",0.0,1000.0,1.0,Linear)),
            ],
            ("math.quantize", "factor") => vec![f!("Factor", v("factor",0.0,10_000.0,1.0,Decade))],
            ("math.quantize", "mode")   =>
                vec![f!("Mode", Enum{key:"mode",opts:&["round","floor","ceil","trunc"]})],
            ("module.vec_to_deflection", "angle_unit") => vec![f!("Degrees", Toggle{key:"degrees"})],
            ("logic.counter", "range_mode") => vec![f!("Normalized", Toggle{key:"normalized"})],
            ("logic.counter", "step") => vec![f!("Step", v("step_param",0.001,10_000.0,1.0,Decade))],
            ("logic.counter", "min_max") => vec![
                f!("Min", v("min_param",-1_000_000.0,1_000_000.0,0.0,Linear)),
                f!("Max", v("max_param",-1_000_000.0,1_000_000.0,10.0,Linear)),
            ],
            ("processing.gyro_3dof", "pointer_mode") | ("processing.gyro_3dof", "mode") =>
                vec![f!("Pointer", EnumPair{key_a:"family",key_b:"axis",opts:gyro_cells(false)})],
            ("processing.gyro_3dof", "steering_mode") =>
                vec![f!("Steering", EnumPair{key_a:"family",key_b:"axis",opts:gyro_cells(true)})],
            ("processing.gyro_3dof", "steering_opts") => vec![
                f!("Exclude Y", Toggle{key:"steering_exclude_y"}),
                f!("Recenter", v("recenter_strength",0.0,4.0,0.0,Linear)),
                f!("Reset ease", v("reset_ease_in",0.0,2.0,0.25,Linear)),
            ],
            // Player and World take no roll mix: in its place they pick their sub-mode.
            ("processing.gyro_3dof", "roll_mix") => {
                let (family, axis) = gyro_mode();
                let steering = family == "steering";
                match (steering, axis.as_str()) {
                    (false, "player" | "jason") => vec![f!("Player", EnumPair{key_a:"family",key_b:"axis",opts:GYRO_SUB_PTR_PLAYER})],
                    (false, "world" | "orient") => vec![f!("World", EnumPair{key_a:"family",key_b:"axis",opts:GYRO_SUB_PTR_WORLD})],
                    (true, "player" | "jason") => vec![f!("Player", EnumPair{key_a:"family",key_b:"axis",opts:GYRO_SUB_STEER_PLAYER})],
                    (true, "world" | "orient") => vec![f!("World", EnumPair{key_a:"family",key_b:"axis",opts:GYRO_SUB_STEER_WORLD})],
                    _ => vec![f!("Roll mix", v("roll_contribution",-100.0,100.0,0.0,Fixed(5.0)))],
                }
            }
            ("processing.gyro_3dof", "hold_offset") => vec![
                f!("Hold pitch", v("hold_pitch",-180.0,180.0,0.0,Fixed(5.0))),
                f!("Hold yaw", v("hold_yaw",-180.0,180.0,0.0,Fixed(5.0))),
                f!("Hold roll", v("hold_roll",-180.0,180.0,0.0,Fixed(5.0))),
            ],
            // Order matches `GyroEdge::ui_rects`' field rects.
            ("processing.gyro_3dof", "edge_turn") => vec![
                f!("Edge turn", Enum{key:"edge_mode",opts:&["off","ramp","momentum","both"]}),
                f!("X only", Toggle{key:"edge_x_only"}),
                f!("Edge zone", v("edge_zone_deg",0.0,170.0,30.0,Fixed(5.0))),
                f!("Blend", v("edge_blend_deg",0.0,170.0,15.0,Fixed(5.0))),
                f!("Gyro kept", v("edge_gyro_keep",0.0,1.0,1.0,Fixed(0.1))),
                f!("Ramp width", v("edge_ramp_deg",0.0,170.0,30.0,Fixed(5.0))),
                f!("Max speed", v("edge_max_dps",0.0,4000.0,180.0,Fixed(20.0))),
                f!("Momentum", v("edge_momentum",0.0,10.0,1.0,Fixed(0.1))),
                f!("Momentum fade", v("edge_decay_s",0.0,30.0,0.0,Fixed(0.1))),
            ],
            // A missing key is Auto, so Auto leads (a missing Enum reads as
            // its first option).
            ("processing.gyro_3dof", "orient_source") =>
                vec![f!("3D source", Enum{key:"orient_source",opts:&["auto","computed","device"]})],
            // The Orientation output's other settings: parts of a module pinned whole only.
            ("processing.gyro_3dof", "orient_scale") =>
                vec![f!("Rotation ×", v("orient_scale",0.05,5.0,1.0,Fixed(0.05)))],
            ("processing.gyro_3dof", "orient_drift") =>
                vec![f!("Drift fix", v("orient_drift",0.0,1.0,0.0,Fixed(0.05)))],
            ("processing.gyro_3dof", "orient_recenter") => vec![
                f!("Auto re-center", Toggle{key:"orient_auto_recenter"}),
                f!("Still below", v("orient_recenter_thresh",0.0005,0.2,0.005,Decade)),
            ],
            ("processing.gyro_3dof", "gyro_invert") => vec![
                f!("yaw", Toggle{key:"inv_yaw"}),
                f!("pitch", Toggle{key:"inv_pitch"}),
                f!("roll", Toggle{key:"inv_roll"}),
            ],
            ("processing.gyro_3dof", "accel_invert") => vec![
                f!("Accel X", Toggle{key:"inv_accel_x"}),
                f!("Accel Y", Toggle{key:"inv_accel_y"}),
                f!("Accel Z", Toggle{key:"inv_accel_z"}),
            ],
            // ── curve option rows ──
            ("module.response_curve", "scale_row") | ("module.twoway_response_curve", "scale_row") => vec![
                f!("Log/Exp", v("scale_t",-1.0,1.0,0.0,Linear)),
                f!("Abs", Toggle{key:"absolute"}),
                f!("Snap", Toggle{key:"snap"}),
            ],
            ("module.vec_response_curve", "scale_row") => vec![
                f!("Log/Exp", v("scale_t",-1.0,1.0,0.0,Linear)),
                f!("Snap", Toggle{key:"snap"}),
            ],
            // Bounds are ±100 to allow extremes, but tuning happens near ±1 — use a
            // fixed 0.1 step (fine 0.01) so dpad/stick can fine-tune, not span-scaled.
            ("module.response_curve", "range_row") | ("module.twoway_response_curve", "range_row") => vec![
                f!("In↓", v("in_min",-100.0,100.0,-1.0,Fixed(0.1))),
                f!("In↑", v("in_max",-100.0,100.0,1.0,Fixed(0.1))),
                f!("Out↓", v("out_min",-100.0,100.0,-1.0,Fixed(0.1))),
                f!("Out↑", v("out_max",-100.0,100.0,1.0,Fixed(0.1))),
            ],
            ("module.vec_response_curve", "range_row") => vec![
                f!("In max", v("in_max",-100.0,100.0,1.0,Fixed(0.1))),
                f!("Out max", v("out_max",-100.0,100.0,1.0,Fixed(0.1))),
            ],
            // ── Vec Reshaper option rows ──
            ("module.vec_reshape", "target_row") => vec![
                f!("Edit", Enum{key:"edit_target",opts:&["gain","boundary"]}),
            ],
            ("module.vec_reshape", "options_row") => vec![
                f!("Symmetry", Enum{key:"symmetry",opts:&["quad4","xmirror"]}),
                f!("Renorm", Toggle{key:"renorm"}),
            ],
            ("module.vec_reshape", "range_row") => vec![
                f!("In max", v("in_max",0.05,2.0,1.0,Linear)),
                f!("Out max", v("out_max",0.05,2.0,1.0,Linear)),
            ],
            ("module.vec_reshape", "grid_row") => vec![
                f!("Grid H", v("grid_x",1.0,16.0,4.0,Linear)),
                f!("Grid V", v("grid_y",1.0,16.0,4.0,Linear)),
                f!("Snap", Toggle{key:"snap"}),
                f!("Trail ms", v("trail_ms",0.0,1000.0,300.0,Decade)),
            ],
            ("module.response_curve", "grid_row") | ("module.vec_response_curve", "grid_row")
            | ("module.twoway_response_curve", "grid_row") => vec![
                f!("Grid H", v("grid_x",1.0,20.0,4.0,Linear)),
                f!("Grid V", v("grid_y",1.0,20.0,4.0,Linear)),
                f!("Trail ms", v("trail_ms",0.0,3000.0,300.0,Decade)),
            ],
            ("module.response_curve", "grid_options_row") | ("module.vec_response_curve", "grid_options_row")
            | ("module.twoway_response_curve", "grid_options_row") => vec![
                f!("Scale grid", Toggle{key:"show_scaled_grid"}),
                f!("Labels", Toggle{key:"show_grid_labels"}),
            ],
            // ── Envelope Generator option rows ──
            // Field order MUST match render_envelope_time_row's published rects:
            // [unit segment, value box] left→right.
            ("generator.envelope", "time_row") => vec![
                f!("Time unit", Enum{key:"timebase", opts:&["ms","s","hz"]}),
                f!("Time", v("time_mul", 0.01, 60_000.0, 500.0, Decade)),
            ],
            ("generator.envelope", "sustain_row") => vec![
                f!("Sustain", v("sustain", 0.0, 1.0, 0.3, Fixed(0.02))),
            ],
            ("generator.envelope", "mode_row") => vec![
                f!("Hold", Toggle{key:"hold"}),
                f!("Bounce", Toggle{key:"bounce"}),
                f!("Loop", Toggle{key:"loop"}),
            ],
            ("generator.envelope", "grid_row") => vec![
                f!("Grid H", v("grid_x",1.0,20.0,4.0,Linear)),
                f!("Grid V", v("grid_y",1.0,20.0,4.0,Linear)),
                f!("Snap", Toggle{key:"snap"}),
            ],
            ("generator.envelope", "grid_options_row") => vec![
                f!("Grid", Toggle{key:"show_grid"}),
                f!("Labels", Toggle{key:"show_grid_labels"}),
            ],
            // ── Trigger scope rows (the oscilloscope's, without Freeze) ──
            ("display.trigscope", "controls") => vec![
                f!("Win ms", v("ts_win_ms",10.0,10_000.0,200.0,Decade)),
                f!("Scale", v("ts_scale",0.000001,100.0,1.0,Decade)),
                f!("Scale in", Enum{key:"ts_axis",opts:&["gyro","accel","value"]}),
                f!("Auto", Toggle{key:"ts_auto"}),
                f!("Uni", Toggle{key:"ts_uni"}),
            ],
            ("display.trigscope", "grid_row") => vec![
                f!("Grid H", v("ts_grid_x",0.0,20.0,4.0,Linear)),
                f!("Grid V", v("ts_grid_y",0.0,20.0,4.0,Linear)),
                f!("Sub", v("ts_grid_sub",1.0,10.0,1.0,Linear)),
                f!("Labels", Toggle{key:"ts_labels"}),
                f!("Stats", Toggle{key:"ts_stats"}),
                f!("Peaks", Toggle{key:"ts_peaks"}),
            ],
            ("module.twoway_response_curve", "hyst_row") => vec![
                f!("Hysteresis", v("hysteresis_pct",0.0,10.0,0.5,Linear)),
                f!("Hysteresis on", Enum{key:"hyst_dir",opts:&["both","up","down"]}),
                f!("Start on up", Toggle{key:"hyst_start_up"}),
            ],
            ("module.twoway_response_curve", "interp_row") => vec![
                f!("Crossover", v("interp_ms",0.0,500.0,50.0,Decade)),
                f!("Peak hold", v("peak_hold_ms",0.0,200.0,0.0,Linear)),
                f!("Peak hold on", Enum{key:"peak_hold_dir",opts:&["up","both","down"]}),
            ],
            ("module.twoway_response_curve", "lane_toggle") => vec![
                f!("Lane", Enum{key:"active_lane",opts:&["up","dn","hy"]}),
            ],
            // Oscilloscope controls row — order matches the rects
            // `render_oscilloscope_controls` publishes: Win (log ms) / Scale
            // (the picked kind's) / its unit / Auto / Bi-Uni / Freeze.
            ("display.oscilloscope", "controls") => vec![
                f!("Win ms", v("osc_win_ms",10.0,10_000.0,200.0,Decade)),
                f!("Scale", v("osc_scale",0.000001,100.0,1.0,Decade)),
                f!("Scale in", Enum{key:"osc_axis",opts:&["gyro","accel","value"]}),
                f!("Auto", Toggle{key:"osc_auto"}),
                f!("Uni", Toggle{key:"osc_uni"}),
                f!("Freeze", Toggle{key:"osc_freeze"}),
            ],
            // Oscilloscope guides row — order matches `osc_grid_row_ui`'s rects.
            ("display.oscilloscope", "grid_row") => vec![
                f!("Grid H", v("osc_grid_x",0.0,20.0,4.0,Linear)),
                f!("Grid V", v("osc_grid_y",0.0,20.0,4.0,Linear)),
                f!("Sub", v("osc_grid_sub",1.0,10.0,1.0,Linear)),
                f!("Labels", Toggle{key:"osc_labels"}),
                f!("Stats", Toggle{key:"osc_stats"}),
                f!("Peaks", Toggle{key:"osc_peaks"}),
            ],
            // Audio Stream Haptics calibration rows + mode block. Ranges/defaults
            // mirror the sliders in viewer.rs `asth_draw_row` / `asth_draw_mode_block`.
            ("module.audio_stream_haptics", "asth_mode_row") => vec![
                f!("Capture", Enum{key:"asth_mode",opts:&["process","focused","system"]}),
                f!("Children", Toggle{key:"asth_include_tree"}),
            ],
            ("module.audio_stream_haptics", "asth_volume") =>
                vec![f!("Volume", v("asth_volume",0.0,2.0,1.0,Linear))],
            ("module.audio_stream_haptics", "asth_release") =>
                vec![f!("Release", v("asth_release",1.0,500.0,30.0,Decade))],
            ("module.audio_stream_haptics", "asth_crossover") =>
                vec![f!("Crossover", v("asth_crossover",60.0,1200.0,250.0,Decade))],
            ("module.audio_stream_haptics", "asth_amplitude") => vec![
                f!("Floor", v("asth_amp_min",0.0,1.0,0.0,Linear)),
                f!("Ceiling", v("asth_amp_max",0.0,1.0,1.0,Linear)),
                f!("Curve", v("asth_curve",0.3,3.0,1.0,Linear)),
            ],
            ("module.audio_stream_haptics", "asth_balance") =>
                vec![f!("Balance", v("asth_freq_bias",-1.0,1.0,0.0,Linear))],
            ("module.audio_stream_haptics", "asth_swap_row") =>
                vec![f!("Swap", Toggle{key:"asth_swap"})],
            ("module.audio_stream_haptics", "asth_bands_row") => vec![
                f!("Split L/R", Toggle{key:"asth_split"}),
                f!("Pure tones", Toggle{key:"asth_pure"}),
            ],
            ("module.audio_stream_haptics", "asth_pads_row") =>
                vec![f!("Trackpads", Enum{key:"asth_pads",opts:&["off","low","high"]})],
            ("module.audio_stream_haptics", "asth_rumble_mix") =>
                vec![f!("Rumble mix", v("asth_modulator",0.0,1.0,1.0,Linear))],
            // Selector mirrors counter's controls.
            ("module.selector", "mode") => vec![f!("Mode", Enum{key:"mode",opts:&["loop","limit","bounce","unlimited"]})],
            ("module.selector", "range_mode") => vec![f!("Normalized", Toggle{key:"normalized"})],
            ("module.selector", "step") => vec![f!("Step", v("step_param",0.001,10_000.0,1.0,Decade))],
            ("module.selector", "min_max") => vec![
                f!("Min", v("min_param",-1_000_000.0,1_000_000.0,0.0,Linear)),
                f!("Max", v("max_param",-1_000_000.0,1_000_000.0,10.0,Linear)),
            ],
            // ── Virtual Menu "options" element (the TWO-row session block) ──
            // Field order MUST match `show_menu_options_row`'s published rects,
            // INCLUDING the conditional touch/gyro sub-fields — both this arm and
            // the renderer gate on the SAME derived `src_touch`/`src_gyro` (with
            // the legacy `pointer_source` fallback), so the lists stay in lockstep
            // however the checkboxes are set. Enum option orders mirror the
            // renderer's ComboBox value lists exactly.
            ("module.menu", "options") => {
                let Some(node) = node else { return vec![]; };
                // Same legacy-derived defaults as the renderer, so a pre-checkbox
                // patch exposes the same conditional fields the body shows.
                let legacy = param_str(node, "pointer_source")
                    .unwrap_or_else(|| "left_stick".to_string());
                let src_touch = param_bool(node, "ptr_touch")
                    .unwrap_or(legacy == "touch1" || legacy == "touch2");
                let src_gyro = param_bool(node, "ptr_gyro")
                    .unwrap_or(false);
                let mut fs = vec![
                    f!("LS", Toggle{key:"ptr_ls"}),
                    f!("RS", Toggle{key:"ptr_rs"}),
                    f!("Touch", Toggle{key:"ptr_touch"}),
                ];
                if src_touch {
                    fs.push(f!("Touch#", Enum{key:"ptr_touch_which",opts:&["touch1","touch2"]}));
                }
                fs.push(f!("Gyro", Toggle{key:"ptr_gyro"}));
                if src_gyro {
                    fs.push(f!("Gyro ax", Enum{key:"ptr_gyro_axes",opts:&["pitch_yaw","pitch_roll"]}));
                    fs.push(f!("Gyro ×", v("ptr_gyro_sens",0.5,8.0,4.0,Linear)));
                }
                fs.push(f!("Show", Enum{key:"activation_mode",opts:&["hold","toggle","touch","never"]}));
                fs.push(f!("Select", Enum{key:"select_on",opts:&["release","press","click"]}));
                fs.push(f!("Deadzone", v("pointer_deadzone",0.0,0.9,0.25,Linear)));
                fs.push(f!("Linger", v("select_linger",0.0,10.0,0.5,Fixed(0.05))));
                fs.push(f!("Sticky", Toggle{key:"hover_sticky"}));
                fs
            }
            // ── Area Mapper "options" row ── order MUST match
            // `show_area_options_row`'s published rects, including the stick-only
            // touch gate and the rectangle-only cell rounding.
            ("module.area_mapper", "options") => {
                let Some(node) = node else { return vec![]; };
                let input = param_str(node, "area_input")
                    .unwrap_or_else(|| "left_stick".to_string());
                let mut fs = vec![
                    f!("Input", Enum{key:"area_input",opts:flexinput_engine::eval::AREA_INPUTS}),
                    f!("Shape", Enum{key:crate::canvas::area_body::AREA_SHAPE_PARAM,opts:&["circle","rect"]}),
                    f!("Sym", Toggle{key:crate::canvas::area_body::AREA_SYM_PARAM}),
                    f!("Pass", Toggle{key:"area_pass_source"}),
                ];
                if !input.starts_with("touch") {
                    fs.push(f!("Touched", Toggle{key:crate::canvas::area_body::AREA_CELL_TOUCH}));
                }
                if param_str(node, crate::canvas::area_body::AREA_SHAPE_PARAM).as_deref()
                    == Some("rect")
                {
                    fs.push(f!("Round", v(crate::canvas::area_body::AREA_CELL_ROUND, 0.0, 1.0, 0.0,
                        FixedScaled { coarse: 5.0, factor: 100.0 })));
                    fs.push(f!("Pressure", v(crate::canvas::area_body::AREA_CELL_PRESSURE, 0.0, 1.0, 0.0,
                        FixedScaled { coarse: 5.0, factor: 100.0 })));
                }
                // A touchpad's motion mode, a Trackball's friction, and the
                // motion's haptic ticks.
                if input.starts_with("touch") {
                    use flexinput_engine::eval as ev;
                    fs.push(f!("Motion", Enum{key:ev::AREA_MOTION_PARAM,opts:ev::AREA_MOTIONS}));
                    let motion = crate::canvas::area_body::area_motion(node).0;
                    if motion == "trackball" {
                        fs.push(f!("Friction", v(ev::AREA_FRICTION_PARAM, ev::TRACKBALL_FRICTION_MIN,
                            ev::TRACKBALL_FRICTION_MAX, ev::TRACKBALL_FRICTION_DEFAULT, Fixed(0.5))));
                    }
                    if motion != "relative" {
                        fs.push(f!("Ticks", v(ev::AREA_TICK_PARAM, 0.0, 1.0, 0.0,
                            FixedScaled { coarse: 10.0, factor: 100.0 })));
                        // While on, their density and softness.
                        if crate::canvas::area_body::area_tick(node) > 0.0 {
                            fs.push(f!("Density", v(ev::AREA_TICK_DENSITY_PARAM, ev::TRACKBALL_TICK_DENSITY_MIN,
                                ev::TRACKBALL_TICK_DENSITY_MAX, ev::TRACKBALL_TICK_DENSITY_DEFAULT, Fixed(2.0))));
                            fs.push(f!("Softness", v(ev::AREA_TICK_SOFT_PARAM, 0.0, 1.0, 0.0,
                                FixedScaled { coarse: 10.0, factor: 100.0 })));
                        }
                    }
                }
                fs
            }
            // ── Area Mapper "layers" row ── order MUST match `show_area_layer_row`:
            // the tabs as one Layer value, Analog, then its period while analog.
            ("module.area_mapper", "layers") => {
                use crate::canvas::area_body as ab;
                let Some(node) = node else { return vec![]; };
                let count = ab::layer_count(node);
                vec![f!("Layer", v(ab::AREA_LAYER_PARAM, 0.0, (count - 1) as f32, 0.0, Fixed(1.0)))]
            }
            // ── Area Mapper "analog" ── its mode, a widget of its own (`rows::analog`).
            ("module.area_mapper", "analog") => {
                let Some(node) = node else { return vec![]; };
                let mut fs = vec![f!("Analog", Toggle{key:flexinput_engine::eval::AREA_LAYER_ANALOG_PARAM})];
                if param_bool(node, flexinput_engine::eval::AREA_LAYER_ANALOG_PARAM)
                    .unwrap_or(false)
                {
                    use flexinput_engine::eval as ev;
                    fs.push(f!("Mix", Enum{key:ev::AREA_LAYER_MIX_PARAM,opts:&["direction","keys"]}));
                    fs.push(f!("Pulse", Enum{key:ev::AREA_LAYER_PULSE_PARAM,opts:&["smooth","pwm"]}));
                    let smooth = node.params.get(ev::AREA_LAYER_PULSE_PARAM).and_then(|v| v.as_str()).map(|s| s != "pwm")
                        .unwrap_or(true);
                    // In the widget's order: the shortest press (or the period), then the
                    // ramp - smooth only - then where half is.
                    if smooth {
                        fs.push(f!("Min", v(ev::AREA_LAYER_HOLD_PARAM, 1.0, 500.0, 34.0, Fixed(1.0))));
                    } else {
                        fs.push(f!("PWM", v(ev::AREA_LAYER_MS_PARAM, 1.0, 1000.0, 50.0, Fixed(5.0))));
                    }
                    if smooth {
                        fs.push(f!("Ramp", v(ev::AREA_LAYER_RAMP_PARAM, 0.0, 1000.0, 0.0, Fixed(10.0))));
                    }
                    fs.push(f!("Half at", v(ev::AREA_LAYER_MID_PARAM, 0.05, 0.95, 0.5, Fixed(0.01))));
                }
                fs
            }
            // ── Area Mapper "press" row ── order MUST match `show_area_press_row`.
            ("module.area_mapper", "press") => {
                use flexinput_engine::eval as ev;
                let Some(node) = node else { return vec![]; };
                let mut fs = vec![f!("One mode", Toggle{key:ev::AREA_PRESS_LOCK_PARAM})];
                if param_bool(node, ev::AREA_PRESS_LOCK_PARAM).unwrap_or(false) {
                    fs.push(f!("Mode", Enum{key:ev::AREA_PRESS_MODE_PARAM,opts:ev::AREA_PRESS_MODES}));
                    fs.push(f!("Time", v(ev::AREA_PRESS_MS_PARAM, 1.0, 5000.0, 200.0, Fixed(5.0))));
                    fs.push(f!("Hold", Toggle{key:ev::AREA_PRESS_HOLD_PARAM}));
                    fs.push(f!("Turbo", Toggle{key:ev::AREA_PRESS_TURBO_PARAM}));
                }
                fs
            }
            // ── Area Mapper "border" settings ── the selected border's gradient,
            // through its param mirrors (`area_sync` carries them into the
            // layout). Order MUST match `border_settings`' published rects:
            // nothing until a border is selected, Gradient alone while it's hard.
            ("module.area_mapper", "border") => {
                use crate::canvas::area_body as ab;
                let Some(node) = node else { return vec![]; };
                let layout = ab::area_layout(node);
                let Some(r) = ab::selected_border(node, &layout) else { return vec![]; };
                let mut fs = vec![f!("Gradient", Toggle{key:ab::AREA_G_ON})];
                if layout.shape == flexinput_core::area::Shape::Circle
                    && matches!(r, flexinput_core::area::BorderRef::Edge(_))
                {
                    fs.push(f!("Square", v(ab::AREA_G_SQ, 0.0, 1.0, 0.0, FixedScaled { coarse: 5.0, factor: 100.0 })));
                    fs.push(f!("Corners", Toggle{key:ab::AREA_G_RC}));
                }
                if !param_bool(node, ab::AREA_G_ON).unwrap_or(false) {
                    return fs;
                }
                fs.push(f!("Width", if ab::border_width_in_degrees(layout.shape, r) {
                    v(ab::AREA_G_W, 0.01, 1.0 / 3.0, 0.05, FixedScaled { coarse: 1.0, factor: 360.0 })
                } else {
                    v(ab::AREA_G_W, 0.01, 1.0, 0.1, FixedScaled { coarse: 1.0, factor: 100.0 })
                }));
                fs.push(f!("Curve", Enum{key:ab::AREA_G_CURVE,opts:&["linear","ease_in","ease_out","s_curve"]}));
                fs.push(f!("Keys", Enum{key:ab::AREA_G_KEYS,opts:ab::KEY_MODES}));
                let keys = param_str(node, ab::AREA_G_KEYS).unwrap_or_default();
                if keys == "threshold" {
                    fs.push(f!("Level", v(ab::AREA_G_THR, 0.0, 1.0, 0.5, Linear)));
                } else {
                    fs.push(f!("Period", v(ab::AREA_G_MS, 1.0, 1000.0, 100.0, Fixed(5.0))));
                }
                if keys == "pwm" {
                    fs.push(f!("Phase", Enum{key:ab::AREA_G_PHASE,opts:ab::PHASES}));
                }
                fs
            }
            _ => vec![],
        }
}
