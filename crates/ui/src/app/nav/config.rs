//! Gamepad navigation + editing of the config overlay (M3.5 / M3.6).
//!
//! This is deliberately a THIN layer over the existing Easy-mode nav so the UX
//! is identical: d-pad / left-stick (and the shared RS cursor) move focus
//! between the pinned tweak-pins, then South enters the SAME widget/curve
//! editors the sub-patch canvas uses. It does that by pointing the shared nav
//! resolvers at the focused config pin via `gamepad_nav.config_nav_sel` (see
//! `nav_config_override`) and, once editing, delegating straight to
//! `nav_drive_subpatch` — so response curves get the full dot nav (highlight,
//! cursor-grab, add/delete, bias, undo), knobs/dropdowns the field editor, etc.
//!
//! The shared editors address a widget as `(outer, inner)`. A pin inside a
//! first-level sub-patch (`source_path == [sp]`, the Easy-mode norm) uses that
//! sub-patch as `outer`; a pin on the tab canvas itself (`[]`, what an
//! Advanced-mode canvas pins) uses [`super::NAV_TAB_CANVAS`]. Deeper pins are
//! focus-only.
//!
//! Output suppression here is the config overlay's own SELECTIVE engine
//! source-block, NOT `ui_nav_suppress`/`io_bypass` (which drop ALL output and
//! would also kill the passthrough).

use super::*;

impl FlexInputApp {
    /// Drive config-overlay focus + editing with the resolved nav device.
    /// Called from `run_gamepad_nav` while the overlay is visible; owns the frame.
    pub(crate) fn nav_drive_config_overlay(
        &mut self,
        ctx: &egui::Context,
        nav: &crate::gamepad_nav::NavInput,
        dt: f32,
    ) {
        use crate::gamepad_nav::{self as gn, EditLevel};

        // The Choose picker (opened from a pinned Remapper/TZ body) is modal
        // and renders in its own over-the-game viewport — drive IT, not the pin
        // nav, while it's open. run_gamepad_nav early-returns into here when the
        // overlay is visible, so this is the only place it can be driven.
        if self.gamepad_nav.kbm_picker_open {
            let step = self.picker_step(nav, dt);
            self.drive_kbm_picker(ctx, step, nav);
            return;
        }
        // The other modals a pad can open from a pinned body. Until these were
        // driven here, the press-mode list opened over the overlay could be
        // neither confirmed nor dismissed: the main nav path that drives it
        // never runs while the overlay owns nav.
        if self.gamepad_nav.press_mode_open {
            let step_dir = self.picker_step_dir(nav, dt);
            self.drive_press_mode_picker(step_dir, nav);
            return;
        }
        if self.gamepad_nav.midi_modal.is_some() {
            let step_dir = self.picker_step_dir(nav, dt);
            self.drive_midi_modal(ctx, step_dir, nav);
            return;
        }

        let targets = crate::config_overlay::config_nav_targets(ctx);
        if targets.is_empty() {
            self.gamepad_nav.config_index = None;
            self.gamepad_nav.config_nav_sel = None;
            self.gamepad_nav.edit_level = EditLevel::Widget;
            self.gamepad_nav.repeat_dir = None;
            return;
        }
        if let Some(i) = self.gamepad_nav.config_index {
            if !targets.iter().any(|(idx, _)| *idx == i) {
                self.gamepad_nav.config_index = None;
                self.gamepad_nav.config_nav_sel = None;
                self.gamepad_nav.edit_level = EditLevel::Widget;
            }
        }

        // A running RWS measure sweep owns the pad wherever it was started: A
        // finishes, B cancels, and pin nav stays frozen until it ends. It must be
        // reachable from here, not only from inside the widget, because a sweep
        // started with the MOUSE turns the overlay click-through (hands-off in
        // `show_config_overlay`), leaving the widget's own buttons unclickable.
        // Only A/B: they're withheld from the game during the sweep, while the
        // rest of the pad (an RT aim button, say) passes through, so RT is not a
        // finish alias here.
        // Real World Calibration's choose step owns the pad: South the mouse output, West
        // the stick output, North the gyro output, East cancels. A choice starts the 360°
        // sweep - with the snapshot to line up against always on - which the handler below
        // then finishes or cancels like any other. See `crate::rws_cal`.
        if let Some((path, inner)) = self.config_rws_cal_choosing() {
            let jsm = self.picker_node(&path, inner).is_some_and(|n| n.module_id == "module.jsm");
            let pick = if nav.is_rising("btn_south") {
                Some("mouse")
            } else if nav.is_rising("btn_west") {
                Some("stick")
            } else if nav.is_rising("btn_north") && !jsm {
                // A JSM config has no gyro output to scale.
                Some("gyro")
            } else {
                None
            };
            let cancel = nav.is_rising("btn_east");
            if pick.is_some() || cancel {
                if let Some(node) = self.picker_tab_node_mut(&path, inner) {
                    match pick {
                        Some(output) => {
                            node.params.insert("cal_output".into(), serde_json::Value::String(output.into()));
                            node.params.insert("cal_ref_shot".into(), serde_json::Value::Bool(true));
                            node.params.insert("cal_pending".into(), serde_json::Value::String("yaw".into()));
                            node.params.insert("cal_measure".into(), serde_json::Value::String("yaw".into()));
                            node.params.insert("cal_session".into(), serde_json::Value::String("guided".into()));
                        }
                        None => {
                            node.params.insert("cal_session".into(), serde_json::Value::String("off".into()));
                        }
                    }
                }
                let canvas = &mut self.tabs[self.active_tab].canvas;
                canvas.mutation_gen = canvas.mutation_gen.wrapping_add(1);
            }
            ctx.request_repaint();
            return;
        }

        if let Some((path, inner)) = self.config_active_rws_sweep() {
            let finish = nav.is_rising("btn_south");
            let cancel = nav.is_rising("btn_east");
            if finish || cancel {
                if let Some(node) = self.picker_tab_node_mut(&path, inner) {
                    if finish {
                        // The widget renderer sees this, back-solves the constant and stops.
                        node.params.insert("cal_finish".into(), serde_json::Value::Bool(true));
                    } else {
                        node.params.insert("cal_measure".into(), serde_json::Value::String("off".into()));
                    }
                }
                // Direct write into the tab's embedded copy: bump the generation so
                // an open sub-patch editor re-pulls instead of writing back stale.
                let canvas = &mut self.tabs[self.active_tab].canvas;
                canvas.mutation_gen = canvas.mutation_gen.wrapping_add(1);
            }
            ctx.request_repaint();
            return;
        }

        // A physical stick that passes through (so the tweak's effect is FELT in
        // game) must NOT also drive the editor. Pick the control input from the
        // pin's passthrough set: right-stick felt → LEFT adjusts; left felt →
        // RIGHT adjusts (and in a curve's dots the right stick leads the cursor
        // between dots, moving the one it grabbed); BOTH felt → the D-pad adjusts
        // and the right stick is the cursor's. D-pad works as the discrete
        // alternative in every case.
        if let Some((outer, _, _)) = self.gamepad_nav.config_nav_sel.clone() {
            self.nav_publish_module_part_focus(ctx, outer);
        }

        use crate::app::ControlInput;
        let editing = self.gamepad_nav.edit_level != EditLevel::Widget;
        let (control, felt) = if editing {
            self.config_control_input()
        } else {
            (ControlInput::LeftStick, crate::app::PinFelt::default())
        };
        // The right stick is this pin's OUTPUT to the game — the setting is felt on
        // it: a curve on the right stick, RWS's stick aim, a patch routing both
        // sticks. Then it is not a stick to aim the overlay with: the LEFT stick
        // leads the cursor, and where both sticks are the game's (the D-pad edits)
        // the pointer rests. The other case is the one from 0.19.0: a pin felt on
        // the left stick leaves the right one to edit it — and to aim with while a
        // dot is picked, moving the dot once it is grabbed.
        let rs_passes = editing && felt.rs;
        let ls_cursor = rs_passes && matches!(control, ControlInput::LeftStick);
        // A curve edited with the right stick standing in for the left (the left passes
        // through, to be felt): while a dot is being picked the right stick still leads the
        // cursor over the graph - to add, delete or grab a dot where it points - and the
        // D-pad steps between dots; once a dot is grabbed, the right stick moves it, and the
        // cursor waits out of sight to come back on the dot.
        let rs_cursor = matches!(control, ControlInput::RightStick)
            && self.gamepad_nav.edit_level == EditLevel::CurveDots;
        // The pointer's stick, whichever one it is this frame.
        let steer = if ls_cursor { nav.lstick } else { nav.rstick };
        if matches!(control, ControlInput::RightStick) && self.gamepad_nav.edit_level == EditLevel::CurveDot {
            self.gamepad_nav.cursor_visible = false;
        }
        // The mirror case: a curve felt on the right stick, so the left one is the
        // pointer - the cursor waits out of sight while a dot is dragged.
        if ls_cursor && self.gamepad_nav.edit_level == EditLevel::CurveDot {
            self.gamepad_nav.cursor_visible = false;
        }
        if (rs_cursor || ls_cursor) && !self.gamepad_nav.cursor_visible && steer.length() > 0.08 {
            if let Some((outer, inner, _)) = self.gamepad_nav.config_nav_sel.clone() {
                if let Some(p) = self.nav_curve_dot_screen(ctx, outer, inner, self.gamepad_nav.curve_dot) {
                    self.gamepad_nav.cursor_pos = p;
                    self.gamepad_nav.cursor_visible = true;
                    self.gamepad_nav.cursor_last_move = std::time::Instant::now();
                }
            }
        }

        // Which stick leads the cursor: the right one, except on a pin whose
        // setting the game feels on the right stick — there the left one leads it,
        // and where both sticks are felt (the D-pad edits) no stick does.
        let cursor_nav = if ls_cursor {
            // The right stick is the game's output: the left one steers the pointer.
            let mut n = nav.clone();
            n.rstick = nav.lstick;
            n
        } else if rs_passes {
            // Both sticks are the game's; the D-pad edits and the pointer rests —
            // and rests means rests: the gyro term goes quiet with the sticks.
            let mut n = nav.clone();
            n.rstick = egui::Vec2::ZERO;
            n.lstick = egui::Vec2::ZERO;
            n.gyro_yaw = 0.0;
            n.gyro_pitch = 0.0;
            n
        } else {
            match control {
                // At the walk the left stick walks and the right is the pointer;
                // editing a pin felt on the right stick, the left edits and the
                // right is the pointer.
                ControlInput::LeftStick => nav.clone(),
                // A curve's dots: the right stick is the editor AND the pointer, so
                // a dot is added, grabbed and dropped where the cursor points.
                ControlInput::RightStick if rs_cursor => nav.clone(),
                // The right stick edits the value here, so the cursor waits for it.
                ControlInput::RightStick => {
                    let mut n = nav.clone();
                    n.rstick = egui::Vec2::ZERO;
                    n
                }
                // No stick is free (both are felt, the D-pad edits): no pointer,
                // gyro term included.
                ControlInput::Dpad => {
                    let mut n = nav.clone();
                    n.rstick = egui::Vec2::ZERO;
                    n.gyro_yaw = 0.0;
                    n.gyro_pitch = 0.0;
                    n
                }
            }
        };
        // The focused pin's rect, for the cursor's window: inside the pin the
        // pointer keeps its aim on the curve graph / card list it is working on.
        let pin_rect = self
            .gamepad_nav
            .config_index
            .and_then(|i| targets.iter().find(|(idx, _)| *idx == i).map(|(_, r)| *r));
        // The gyro rides the pointer here as it does in the layout — except on a pin
        // the game feels on the gyro (RWS's rotation, a curve on the gyro): that gyro
        // is the game's to feel with, and a pointer on it would swing the aim at the
        // same time. Same fine term as the layout's pointer.
        const OVERLAY_GYRO_FINE: f32 = 3000.0;
        let gyro_fine = if editing && felt.gyro { 0.0 } else { OVERLAY_GYRO_FINE };
        self.config_update_cursor(ctx, &cursor_nav, dt, pin_rect, gyro_fine);

        // ── Editing: delegate to the shared sub-patch nav dispatch ───────────
        // The override (config_nav_sel) makes `nav_drive_subpatch`'s resolvers
        // target the config pin, so the real curve/field/toggle drivers edit it
        // with identical UX. Its Widget-level branch is skipped here (edit_level
        // != Widget), so it never touches the sub-patch's own selection.
        if editing {
            if let Some((outer, inner, elem)) = self.gamepad_nav.config_nav_sel.clone() {
                let rt_rising = nav.rt_down && !self.gamepad_nav.prev_rt;
                let lt_rising = nav.lt_down && !self.gamepad_nav.prev_lt;
                // The measure widget: bespoke South/East flow (not field-walking).
                // RWS Aim's and the JSM Config one are the same procedure on the
                // same params, so one driver serves both.
                if elem == "measure"
                    && matches!(
                        self.nav_selected_module_id(outer).as_deref(),
                        Some("processing.rws") | Some("module.jsm")
                    )
                {
                    self.nav_drive_rws_measure(ctx, outer, inner, nav, rt_rising);
                    return;
                }
                let dnav = if ls_cursor {
                    // The left stick is the pointer and the right one is the game's
                    // output, so neither is the editor's stick: the D-pad (live
                    // through `step_dir`) steps, as the user drives it.
                    let mut n = nav.clone();
                    n.lstick = egui::Vec2::ZERO;
                    n.rstick = egui::Vec2::ZERO;
                    n
                } else {
                    match control {
                        // LS already drives the editor's stick role.
                        ControlInput::LeftStick => nav.clone(),
                        // Picking a dot: the right stick is the cursor, the D-pad steps.
                        ControlInput::RightStick if rs_cursor => {
                            let mut n = nav.clone();
                            n.lstick = egui::Vec2::ZERO;
                            n.rstick = egui::Vec2::ZERO;
                            n
                        }
                        // RS → the editor's "left stick" role; LS freed for passthrough.
                        ControlInput::RightStick => {
                            let mut n = nav.clone();
                            n.lstick = nav.rstick;
                            n.rstick = egui::Vec2::ZERO;
                            n
                        }
                        // Both sticks pass through: zero them so only the D-pad
                        // (still live via `step_dir`) adjusts the param.
                        ControlInput::Dpad => {
                            let mut n = nav.clone();
                            n.lstick = egui::Vec2::ZERO;
                            n.rstick = egui::Vec2::ZERO;
                            n
                        }
                    }
                };
                self.nav_drive_subpatch(ctx, outer, &dnav, dt, rt_rising, lt_rising);
            } else {
                self.gamepad_nav.edit_level = EditLevel::Widget;
            }
            return;
        }

        // ── Widget level: focus nav between config pins ──────────────────────
        // The walk's stops: each pin, and on a module pinned whole each of its fields and
        // parts (`nav_widget_stops`) - nothing to go into and out of.
        let stops = self.config_stops(ctx, &targets);
        // The cursor focuses whatever stop it hovers (pointer-style pick): the smallest.
        if self.gamepad_nav.cursor_visible {
            let cp = self.gamepad_nav.cursor_pos;
            if let Some(stop) = stops.iter().filter(|s| s.3.contains(cp)).min_by(|a, b| a.3.area().total_cmp(&b.3.area())) {
                let stop = stop.clone();
                self.config_select_stop(&stop);
            }
        }

        // Point the shared resolvers at the focused pin (drives South-enter's
        // `nav_selected_kind`, and the editors once entered).
        self.gamepad_nav.config_nav_sel = self.config_pin_outer_inner_elem();

        // Select on a JSM fader the walk is on, whose setting splits or joins.
        if let Some((outer, _, _)) = self.gamepad_nav.config_nav_sel.clone() {
            if self.nav_jsm_pair_select(ctx, outer, nav) {
                ctx.request_repaint();
                return;
            }
        }

        // South / RT → enter the SAME editor the sub-patch canvas would, chosen
        // by widget kind (mirrors the Widget-level enters in nav_drive_subpatch).
        if nav.is_rising("btn_south") || (nav.rt_down && !self.gamepad_nav.prev_rt) {
            // Real World Calibration is one button: South presses it, starting the guided
            // calibration's choose step rather than entering an editor.
            if let Some((outer, inner, elem)) = self.gamepad_nav.config_nav_sel.clone() {
                if elem == crate::rws_cal::ELEMENT {
                    self.set_subpatch_param_str(outer, inner, "cal_session", "choose");
                    let canvas = &mut self.tabs[self.active_tab].canvas;
                    canvas.mutation_gen = canvas.mutation_gen.wrapping_add(1);
                    ctx.request_repaint();
                    return;
                }
            }
            if let Some((outer, _, _)) = self.gamepad_nav.config_nav_sel.clone() {
                // On a section heading of a module pinned whole: South folds or unfolds it.
                if self.nav_flip_section_fold(ctx, outer) {
                    return;
                }
                // On a field of a module pinned whole that flips (a toggle in a row): South
                // flips it there and then.
                if matches!(self.nav_selected_kind(outer), NavWidgetKind::MultiField | NavWidgetKind::Value) {
                    if let Some(k) = self.gamepad_nav.module_field {
                        if self.nav_flip_toggle_field(outer, k) {
                            ctx.request_repaint();
                            return;
                        }
                    }
                }
                match self.nav_selected_kind(outer) {
                    NavWidgetKind::Curve => {
                        self.gamepad_nav.edit_level = EditLevel::CurveDots;
                        self.gamepad_nav.curve_return_level = EditLevel::Widget;
                        self.gamepad_nav.curve_dot = 0;
                        self.gamepad_nav.curve_sustain_focus = false;
                        self.gamepad_nav.edit_baseline =
                            Some(Box::new(self.tabs[self.active_tab].canvas.snapshot_for_undo()));
                        ctx.request_repaint();
                        return;
                    }
                    NavWidgetKind::Value | NavWidgetKind::Dropdown | NavWidgetKind::MultiField => {
                        let kind = self.nav_selected_kind(outer);
                        self.gamepad_nav.edit_level = EditLevel::Editing;
                        self.gamepad_nav.fine_increment = false;
                        // On a field of a module pinned whole: that field.
                        self.gamepad_nav.field_index = self.gamepad_nav.module_field.unwrap_or(0);
                        self.gamepad_nav.edit_baseline =
                            Some(Box::new(self.tabs[self.active_tab].canvas.snapshot_for_undo()));
                        if matches!(kind, NavWidgetKind::Dropdown) {
                            self.nav_set_dropdown_popup(ctx, outer, true);
                        }
                        ctx.request_repaint();
                        return;
                    }
                    NavWidgetKind::Toggle => {
                        let base = self.tabs[self.active_tab].canvas.snapshot_for_undo();
                        if self.nav_toggle_switch(outer) {
                            self.tabs[self.active_tab].canvas.commit_undo_if_changed(base);
                        }
                        ctx.request_repaint();
                        return;
                    }
                    NavWidgetKind::Remapper => {
                        // Remapper / Map Action / Combiner whole-module pin: enter
                        // scroll mode (Learn/assign a mapping live). Delegation to
                        // `nav_drive_subpatch` handles the rest via the override.
                        self.gamepad_nav.edit_level = EditLevel::RemapScroll;
                        self.gamepad_nav.edit_baseline =
                            Some(Box::new(self.tabs[self.active_tab].canvas.snapshot_for_undo()));
                        ctx.request_repaint();
                        return;
                    }
                    NavWidgetKind::TouchZones => {
                        // Touch Zones pad: enter line editing (seeds the focused
                        // line + snapshots one coalesced undo, like Easy mode).
                        self.nav_tz_enter(outer);
                        ctx.request_repaint();
                        return;
                    }
                    NavWidgetKind::TouchZoneCards => {
                        // Touch Zones mapping list: enter the zone-tab + Learn flow.
                        self.gamepad_nav.edit_level = EditLevel::TzCards;
                        self.gamepad_nav.edit_baseline =
                            Some(Box::new(self.tabs[self.active_tab].canvas.snapshot_for_undo()));
                        ctx.request_repaint();
                        return;
                    }
                    _ => {}
                }
            }
        }

        // Directional focus move, 8-way like the Easy body's (d-pad edges, else
        // a left-stick step each time it's pushed to a new direction).
        let mut step = self.gamepad_nav.dpad_step(nav);
        if step.is_none() {
            let held = self.gamepad_nav.repeat_step.filter(|_| self.gamepad_nav.repeat_dir.is_some());
            match gn::stick_step(nav.lstick, 0.5, held) {
                Some(s) => {
                    if held != Some(s) {
                        step = Some(s);
                    }
                    self.gamepad_nav.repeat_step = Some(s);
                    self.gamepad_nav.repeat_dir = gn::stick_dir(nav.lstick);
                }
                None => {
                    self.gamepad_nav.repeat_step = None;
                    self.gamepad_nav.repeat_dir = None;
                }
            }
        }
        if let Some(step) = step {
            let cur_pos = self.config_stop_at(&stops);
            let rects: Vec<egui::Rect> = stops.iter().map(|s| s.3).collect();
            let next_pos = match cur_pos {
                // Keeping to its lane, as the Easy body's walk does.
                Some(cur) => gn::step_in_lane(
                    &mut self.gamepad_nav.config_lane, 0, (cur, rects[cur]),
                    rects.iter().copied().enumerate().filter(|&(i, _)| i != cur), step,
                ),
                None => nearest_rect_in_dir(&rects, None, step),
            };
            if let Some(next_pos) = next_pos {
                let stop = stops[next_pos].clone();
                self.config_select_stop(&stop);
            }
            ctx.request_repaint();
        }
    }

    /// The config overlay walk's stops, on the screen: each of its pad-navigable pins
    /// (`targets`), and for a module pinned whole its own stops instead (`nav_widget_stops`,
    /// as drawn on the overlay) - as `(item, part, field, rect)`.
    fn config_stops(&self, ctx: &egui::Context, targets: &[(usize, egui::Rect)]) -> Vec<super::fields::EasyStop> {
        use crate::canvas::node::LayoutItem;
        let Some(tab) = self.tabs.get(self.active_tab) else { return Vec::new() };
        let mut out = Vec::new();
        for (idx, rect) in targets {
            let widget = match tab.config.items.get(*idx) {
                Some(LayoutItem::Module(m)) => self
                    .picker_node(&m.source_path, egui_snarl::NodeId(m.inner_node_id))
                    .and_then(|n| Self::nav_widget_stops(
                        ctx, crate::canvas::viewer::curve_ui_module_id(n), &m.element_id, m.inner_node_id,
                        crate::canvas::viewer::config_overlay_viewport(),
                    )),
                _ => None,
            };
            match widget {
                Some(stops) => out.extend(stops.into_iter().map(|(p, f, r)| (*idx, Some(p), f, r))),
                None => out.push((*idx, None, None, *rect)),
            }
        }
        out
    }

    /// Which of `stops` the config overlay's walk is on: its focused pin, and on a module
    /// pinned whole its stop there - or the first of that pin's, where its stop is gone.
    fn config_stop_at(&self, stops: &[super::fields::EasyStop]) -> Option<usize> {
        let i = self.gamepad_nav.config_index?;
        let (part, field) = if self.gamepad_nav.module_part_item == Some(i) {
            (self.gamepad_nav.module_part.clone(), self.gamepad_nav.module_field)
        } else {
            (None, None)
        };
        stops.iter().position(|s| s.0 == i && s.1 == part && s.2 == field)
            .or_else(|| stops.iter().position(|s| s.0 == i))
    }

    /// Put the config overlay's walk on `stop`: its pin focused, and on a module pinned whole
    /// its part and field.
    fn config_select_stop(&mut self, stop: &super::fields::EasyStop) {
        self.gamepad_nav.config_index = Some(stop.0);
        self.gamepad_nav.module_part = stop.1.clone();
        self.gamepad_nav.module_field = stop.2;
        self.gamepad_nav.module_part_item = stop.1.as_ref().map(|_| stop.0);
    }

    /// The overlay's pointer, kept inside the widget the pad is working on — the
    /// curve's graph, the card list's visible band, else the focused pin — and
    /// roaming the monitor (the overlay covers it at origin) while the pad walks
    /// the pins. Mirrors `update_nav_cursor` through the shared `nav_cursor_drive`,
    /// gyro term included: the pad is aimed at the pin, so tilting walks the
    /// pointer there as it does in the layout. `gyro_fine` is 0 on a pin the game
    /// feels on the gyro (RWS's rotation, a curve on the gyro) — there the tilt is
    /// the game's to feel with, and a pointer on it would swing the aim.
    fn config_update_cursor(
        &mut self,
        ctx: &egui::Context,
        nav: &crate::gamepad_nav::NavInput,
        dt: f32,
        pin_rect: Option<egui::Rect>,
        gyro_fine: f32,
    ) {
        let mon = ctx
            .input(|i| i.viewport().monitor_size)
            .filter(|s| s.x > 1.0 && s.y > 1.0)
            .unwrap_or(egui::vec2(1920.0, 1080.0));
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, mon);
        // The window: the focused pin's graph / card band / rect, the monitor while
        // the pad walks the pins. Every rect the overlay's bodies publish is already
        // in this screen's space — it covers the monitor at its origin.
        let outer = self.gamepad_nav.config_nav_sel.as_ref().map(|(outer, _, _)| *outer);
        let lock = match outer {
            Some(outer) => self.nav_cursor_lock(ctx, outer, pin_rect, screen),
            None => NavCursorLock::roaming(screen),
        };
        // The stick is already the one the pin leaves free (`cursor_nav` in
        // `nav_drive_config_overlay`); the gyro rides along at the layout's rate.
        let gyro = egui::vec2(nav.gyro_yaw, nav.gyro_pitch);
        self.nav_cursor_drive(lock, screen, nav.rstick, gyro, gyro_fine, 0.08, dt);
        // The pointer pages a card list that overflows: parked against the pin's
        // edge, its cards glide to meet the cursor, and the frames must keep coming.
        if self.nav_publish_cursor_scroll(ctx, outer, lock, dt) {
            ctx.request_repaint();
        }
    }

    /// `(outer, inner node, element_id)` for the gamepad-focused config pin —
    /// `outer` being its sub-patch, or [`super::NAV_TAB_CANVAS`] for a node on
    /// the tab canvas itself. `None` with no focus, or for a pin nested deeper
    /// than one sub-patch (focus-only).
    fn config_pin_outer_inner_elem(&self) -> Option<(egui_snarl::NodeId, egui_snarl::NodeId, String)> {
        use crate::canvas::node::LayoutItem;
        let i = self.gamepad_nav.config_index?;
        let tab = self.tabs.get(self.active_tab)?;
        let LayoutItem::Module(m) = tab.config.items.get(i)? else { return None };
        let outer = match m.source_path.as_slice() {
            [] => super::NAV_TAB_CANVAS,
            [sp] => egui_snarl::NodeId(*sp),
            _ => return None,
        };
        Some((outer, egui_snarl::NodeId(m.inner_node_id), m.element_id.clone()))
    }

    /// While a Remapper / Touch Zones mapping-list pin is being card-navigated in
    /// the config overlay, `(outer, inner, mappings-scope)` so the overlay can
    /// republish the selection channels with ITS viewport pass and draw the card
    /// glow on ITS layer (the shared drawer is viewport-agnostic; the nav driver
    /// stamps the root viewport's pass, which never matches the overlay's).
    pub(crate) fn config_remap_glow(&self) -> Option<(egui_snarl::NodeId, egui_snarl::NodeId, String)> {
        use crate::gamepad_nav::EditLevel;
        if !matches!(
            self.gamepad_nav.edit_level,
            EditLevel::RemapScroll | EditLevel::RemapCard | EditLevel::RemapMove | EditLevel::TzCards
        ) {
            return None;
        }
        let (outer, inner, _) = self.gamepad_nav.config_nav_sel.as_ref()?;
        let scope = self.nav_remap_mappings_key(*outer).to_string();
        Some((*outer, *inner, scope))
    }

    /// Which physical input adjusts the currently-focused config pin, and which
    /// continuous inputs that pin PASSES through to be felt in the game
    /// (`PinFelt`: the right stick, the left stick, the gyro). Derived from the
    /// pin's resolved passthrough set (which already accounts for the live
    /// topology — see `config_route::control_input_from_pins`).
    ///
    /// The felt set is what decides who steers the pointer: an input the game is
    /// feeling is not an input to aim the overlay with, so the overlay hands the
    /// pointer to the free one — the left stick when the pin is felt on the right,
    /// no gyro term when the pin is felt on the gyro.
    pub(crate) fn config_control_input(&self) -> (crate::app::ControlInput, crate::app::PinFelt) {
        use crate::app::ControlInput;
        let Some((outer, inner, _)) = self.gamepad_nav.config_nav_sel.as_ref() else {
            return (ControlInput::LeftStick, crate::app::PinFelt::default());
        };
        let snarl = &self.tabs[self.active_tab].canvas.snarl;
        let path = super::nav_path(*outer);
        // A module that reads a PICKED signal off its AutoMap input (a curve,
        // an Area Mapper) passes that signal: the general walk can't see it.
        let picked = self.picker_node(&path, *inner).is_some_and(|n| {
            n.module_id == "module.area_mapper" || crate::canvas::viewer::is_automap_curve(&n.module_id)
        });
        let pins = if picked {
            crate::app::config_passthrough_pins_for(snarl, &path, inner.0, None, None)
        } else {
            crate::app::config_passthrough_pins(snarl, &path, inner.0)
        };
        match pins {
            Some((_, pins)) => (
                crate::app::control_input_from_pins(&pins),
                crate::app::PinFelt::from_pins(&pins),
            ),
            None => (ControlInput::LeftStick, crate::app::PinFelt::default()),
        }
    }

    /// The pad pins the config overlay's navigation is reading right now, which therefore
    /// never reach the game - not even as part of the focused pin's passthrough, which is
    /// how they leaked: a pin that reads the left stick, or one with no pins of its own
    /// (passthrough = the whole pad), let the stick and d-pad that were walking the overlay
    /// drive the game too.
    ///
    /// The d-pad, the face buttons, the bumpers and Back/Start are the pad's to
    /// navigate with throughout. So are the continuous inputs the overlay drives
    /// with, and a stick is never in two jobs at once — pointer, editor, the game's
    /// felt output: on a pin the game FEELS on the right stick (a curve on it, RWS's
    /// stick aim, a patch routing both sticks) the right stick passes through to be
    /// felt and the LEFT one leads the cursor; on a pin felt on the left stick the
    /// right one edits; on a pin felt on neither, the right one is the pointer. The
    /// gyro joins the pointer as it does in the layout, so it is kept from the game
    /// on every pin that is not felt on the gyro — and is the game's, pointer
    /// without a gyro term, on the ones that are (RWS's rotation, a curve on the
    /// gyro). See `FlexInputApp::config_blocks_pin` for the other layer. A running
    /// calibration sweep is the one thing that reads the pad itself: it measures the
    /// stick and the pad's turn, in the game, so only South and East are kept back
    /// for it. The triggers enter and back out of editors at the walk, so they are
    /// kept back there.
    pub(crate) fn config_nav_reserved_pins(&self) -> Vec<&'static str> {
        use crate::gamepad_nav::EditLevel;
        let editing = self.gamepad_nav.edit_level != EditLevel::Widget;
        let (control, felt) = if editing {
            self.config_control_input()
        } else {
            (crate::app::ControlInput::LeftStick, crate::app::PinFelt::default())
        };
        if self.config_rws_cal_choosing().is_some() {
            return vec!["btn_south", "btn_east", "btn_west", "btn_north"];
        }
        nav_reserved_pins(self.config_active_rws_sweep().is_some(), editing, control, felt)
    }

    /// The Real World Calibration pin whose node is choosing what to calibrate
    /// (`cal_session` = `choose`), as its `(source_path, inner)` address.
    fn config_rws_cal_choosing(&self) -> Option<(Vec<usize>, egui_snarl::NodeId)> {
        self.tabs[self.active_tab].config.items.iter().find_map(|it| {
            let crate::canvas::node::LayoutItem::Module(m) = it else { return None };
            if m.element_id != crate::rws_cal::ELEMENT {
                return None;
            }
            // RWS Aim's or a JSM Config's: the same procedure on the same params.
            let inner = egui_snarl::NodeId(m.inner_node_id);
            let node = self.picker_node(&m.source_path, inner)?;
            let choosing = node.params.get("cal_session").and_then(|v| v.as_str()) == Some("choose");
            choosing.then(|| (m.source_path.clone(), inner))
        })
    }

    /// The config pin whose node is mid measure sweep (`cal_measure` =
    /// pitch/yaw), as its `(source_path, inner)` address. Only one runs at a time.
    ///
    /// Both RWS Aim and the JSM Config tune panel run this same sweep on the same
    /// params, and both are reached the same way once one is running — so this
    /// asks what the node is DOING rather than which module it is.
    pub(crate) fn config_active_rws_sweep(&self) -> Option<(Vec<usize>, egui_snarl::NodeId)> {
        self.tabs[self.active_tab].config.items.iter().find_map(|it| {
            let crate::canvas::node::LayoutItem::Module(m) = it else { return None };
            let inner = egui_snarl::NodeId(m.inner_node_id);
            let node = self.picker_node(&m.source_path, inner)?;
            let runs_sweep = matches!(node.module_id.as_str(), "processing.rws" | "module.jsm");
            let cm = node.params.get("cal_measure").and_then(|v| v.as_str());
            (runs_sweep && matches!(cm, Some("pitch" | "yaw")))
                .then(|| (m.source_path.clone(), inner))
        })
    }

    /// Bespoke gamepad flow for the RWS "measure" auto-cal widget while entered
    /// and idle: ◄► pick the method (pitch/yaw), ▲▼ the output, Y toggles snapshot
    /// comparison (360° only), A starts the highlighted method, B backs out.
    /// Chosen over field-walking because South/East read far clearer. Once a
    /// sweep runs, `nav_drive_config_overlay` takes A (finish) / B (cancel).
    pub(crate) fn nav_drive_rws_measure(
        &mut self,
        ctx: &egui::Context,
        outer: egui_snarl::NodeId,
        inner: egui_snarl::NodeId,
        nav: &crate::gamepad_nav::NavInput,
        rt_rising: bool,
    ) {
        let south = nav.is_rising("btn_south") || rt_rising;
        let east = nav.is_rising("btn_east");
        let mut wrote = false;
        if nav.is_rising("dpad_left") {
            self.set_subpatch_param_str(outer, inner, "cal_pending", "pitch");
            wrote = true;
        }
        if nav.is_rising("dpad_right") {
            self.set_subpatch_param_str(outer, inner, "cal_pending", "yaw");
            wrote = true;
        }
        // Up/Down flips which OUTPUT gets calibrated (Mouse ↔ Stick).
        if nav.is_rising("dpad_up") || nav.is_rising("dpad_down") {
            let cur = self.get_subpatch_param_str(outer, inner, "cal_output");
            let next = if cur.as_deref() == Some("stick") { "mouse" } else { "stick" };
            self.set_subpatch_param_str(outer, inner, "cal_output", next);
            wrote = true;
        }
        // Y toggles the snapshot-comparison reference (only used by 360° yaw).
        if nav.is_rising("btn_north") {
            let s = self.get_subpatch_param_bool(outer, inner, "cal_ref_shot").unwrap_or(false);
            self.set_subpatch_param_bool(outer, inner, "cal_ref_shot", !s);
            wrote = true;
        }
        if south {
            let pending = self.get_subpatch_param_str(outer, inner, "cal_pending")
                .filter(|p| p == "pitch" || p == "yaw")
                .unwrap_or_else(|| "yaw".into());
            self.set_subpatch_param_str(outer, inner, "cal_measure", &pending);
            wrote = true;
        } else if east {
            self.gamepad_nav.edit_level = crate::gamepad_nav::EditLevel::Widget;
        }
        // These are direct writes into the tab's embedded sub-patch copy. Bump the
        // canvas generation (no undo entry — calibration state is transient) so an
        // open sub-patch editor re-pulls it instead of keeping, and possibly writing
        // back, its stale copy.
        if wrote {
            let canvas = &mut self.tabs[self.active_tab].canvas;
            canvas.mutation_gen = canvas.mutation_gen.wrapping_add(1);
        }
        ctx.request_repaint();
    }

    /// The focused value-field the config overlay should draw a glow ring on:
    /// `(inner_node_id, element_id, field_index)`, or `None` when not
    /// field-editing a config pin. Computed BEFORE the overlay viewport closure
    /// (which can't borrow `app`); the closure feeds it to `draw_config_field_glow`.
    pub(crate) fn config_field_glow_target(&self) -> Option<(usize, String, usize)> {
        if self.gamepad_nav.edit_level != crate::gamepad_nav::EditLevel::Editing {
            return None;
        }
        let (_, inner, elem) = self.gamepad_nav.config_nav_sel.as_ref()?;
        // Working in a part of a whole-module pin: the part's field.
        let elem = match (&self.gamepad_nav.module_part, elem.as_str()) {
            (Some(part), "whole_module") => part.clone(),
            _ => elem.clone(),
        };
        Some((inner.0, elem, self.gamepad_nav.field_index))
    }


}

/// Redraw the focused value-field's bloom ring in the config overlay's OWN
/// viewport. `nav_publish_field_hud` draws it on the main window, which never
/// reaches the overlay (a separate always-on-top window rendered after nav runs)
/// — so the "glow on specific values" was invisible over the game. The renderer
/// publishes the per-field rects in this viewport's pass, so reading them here
/// and painting on the overlay ctx lands the glow in the right spot. Free fn (not
/// a method) so it can run inside the viewport closure, like `draw_remap_card_glow`.
/// `host` is the layer the overlay body renders in.
pub(crate) fn draw_config_field_glow(
    ctx: &egui::Context,
    target: Option<(usize, String, usize)>,
    host: egui::LayerId,
    pin: Option<egui::Rect>,
) {
    let Some((inner_uid, elem, field_idx)) = target else { return };
    let accent = crate::widgets::NavHighlightStyle::of(ctx).accent;
    let field_rects: Option<(u64, Vec<egui::Rect>)> =
        ctx.data(|d| d.get_temp(egui::Id::new(("gp_nav_field_rects", inner_uid, elem))));
    if let Some(fr) = field_rects
        .filter(|(pass, _)| *pass == ctx.cumulative_pass_nr())
        .and_then(|(_, frs)| frs.get(field_idx).copied())
        .filter(|r| FlexInputApp::nav_ring_is_worth_drawing(r))
    {
        FlexInputApp::paint_field_glow_ring(ctx, fr, accent, host, ctx.content_rect());
    }
    // The field's name and value, over the part it's in (inside a whole-module pin) or the
    // pin - the one sign of which field it is where its row doesn't say where its fields are.
    let label = ctx.data(|d| d.get_temp::<(u64, String)>(super::fields::config_field_hud_id()))
        .filter(|(p, _)| crate::widgets::nav_pass_matches(ctx, *p))
        .map(|(_, l)| l);
    let item = crate::canvas::viewer::module_part_focus_rect(ctx, inner_uid).or(pin);
    if let (Some(label), Some(item)) = (label, item) {
        super::fields::paint_field_label_pill(
            ctx, egui::Id::new("gp_nav_config_field_hud"), item, &label, accent, host, ctx.content_rect(),
        );
    }
}

/// The rect a step from the current one lands on (top-left-most when none), by
/// the rules of every walk over a layout (`gamepad_nav::nearest_rect_toward`).
fn nearest_rect_in_dir(
    rects: &[egui::Rect],
    cur: Option<usize>,
    step: crate::gamepad_nav::NavStep,
) -> Option<usize> {
    if rects.is_empty() {
        return None;
    }
    let cur = match cur.filter(|&i| i < rects.len()) {
        Some(i) => i,
        None => {
            return rects
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    let (ca, cb) = (a.center(), b.center());
                    (ca.y, ca.x)
                        .partial_cmp(&(cb.y, cb.x))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(i, _)| i);
        }
    };
    crate::gamepad_nav::nearest_rect_toward(
        rects[cur],
        rects.iter().copied().enumerate().filter(|&(i, _)| i != cur),
        step,
    )
}

/// The rule behind [`FlexInputApp::config_nav_reserved_pins`], on its inputs: a
/// calibration sweep running, an editor open, the stick that editor took, and
/// [`PinFelt`] — which continuous inputs the focused pin passes through to be felt
/// in the game.
///
/// A stick is never in two jobs at once — steering the overlay's pointer, editing
/// the value, being the game's felt output. The third outranks the other two,
/// because it is what the user is watching: on a pin the game feels on the right
/// stick, the right stick is the game's and the LEFT one leads the cursor (see
/// `nav_drive_config_overlay`). The pointer carries a gyro term like the layout's,
/// so the gyro is the overlay's — kept from the game — exactly on the pins that do
/// not feel it.
pub(crate) fn nav_reserved_pins(
    sweep: bool,
    editing: bool,
    control: crate::app::ControlInput,
    felt: crate::app::PinFelt,
) -> Vec<&'static str> {
    use crate::app::ControlInput;
    const LS: [&str; 3] = ["left_stick", "left_stick_x", "left_stick_y"];
    const RS: [&str; 3] = ["right_stick", "right_stick_x", "right_stick_y"];
    const GYRO: [&str; 3] = ["gyro_x", "gyro_y", "gyro_z"];
    if sweep {
        return vec!["btn_south", "btn_east"];
    }
    let mut r: Vec<&'static str> = vec![
        "dpad", "dpad_x", "dpad_y", "dpad_up", "dpad_down", "dpad_left", "dpad_right",
        "btn_south", "btn_east", "btn_north", "btn_west", "btn_lb", "btn_rb", "btn_back", "btn_start",
    ];
    match if editing { control } else { ControlInput::LeftStick } {
        // Walking between pins: the left one walks, the right one is the pointer,
        // and no setting is being felt - both sticks are the overlay's.
        ControlInput::LeftStick if !editing => {
            r.extend(LS);
            r.extend(RS);
        }
        // Editing a pin the game feels on the RIGHT stick (a curve on it, RWS's
        // stick aim): the right stick is the output being felt and the left one
        // leads the cursor. Keeping the right stick back here is editing blind.
        ControlInput::LeftStick => {
            r.extend(LS);
            // With nothing of the pin felt on the right stick (a gyro-fed row, a
            // knob), the right stick is free to be the pointer - so it is the
            // overlay's, and kept from the game.
            if !felt.rs {
                r.extend(RS);
            }
        }
        // The right stick IS the editor here (kept back by that alone): the left
        // stays the game's, which is the whole point of the passthrough - you feel
        // the tweak on the stick the pin reads.
        ControlInput::RightStick => r.extend(RS),
        // Both sticks are routed to the game, so the D-pad edits, the pointer rests,
        // and both sticks are felt.
        ControlInput::Dpad => {}
    }
    // The pointer tilts with the gyro, as it does in the layout, wherever the game
    // is not feeling the gyro itself: a tilt that steers the pin must not also
    // swing the aim. Where the pointer rests — both sticks felt, the D-pad edits —
    // it claims nothing, the gyro included.
    let pointer_rests = editing && matches!(control, ControlInput::Dpad);
    if !pointer_rests && !felt.gyro {
        r.extend(GYRO);
    }
    if !editing {
        // At the walk the triggers enter and back out of editors.
        r.extend(["left_trigger", "right_trigger"]);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::nav_reserved_pins;
    use crate::app::{ControlInput, PinFelt};

    // A field edited on the config overlay is named over its pin: handing the overlay the
    // label and drawing it go through without the context deadlocking - asking for the pass
    // inside `data_mut` hung the app the moment a field was edited there.
    #[test]
    fn a_config_fields_label_is_handed_over_and_drawn() {
        let ctx = egui::Context::default();
        crate::app::fonts::setup_fonts(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 400.0));
        let pin = egui::Rect::from_min_size(egui::pos2(100.0, 200.0), egui::vec2(200.0, 60.0));
        let mut drawn = false;
        for t in 0..3 {
            let raw = egui::RawInput { screen_rect: Some(screen), time: Some(t as f64 / 30.0), ..Default::default() };
            let out = ctx.run(raw, |ctx| {
                super::super::fields::publish_config_field_label(ctx, "Exp = 0.500".into());
                egui::CentralPanel::default().show(ctx, |ui| {
                    super::draw_config_field_glow(ui.ctx(), Some((7, "scale_row".into(), 0)), ui.layer_id(), Some(pin));
                });
            });
            fn has(s: &egui::Shape, words: &str) -> bool {
                match s {
                    egui::Shape::Text(t) => t.galley.text() == words,
                    egui::Shape::Vec(v) => v.iter().any(|s| has(s, words)),
                    _ => false,
                }
            }
            drawn = out.shapes.iter().any(|c| has(&c.shape, "Exp = 0.500"));
        }
        assert!(drawn, "the field's label is drawn over its pin");
    }

    // Walking between pins uses the d-pad, the left stick, the face buttons, the
    // right stick (it is the pointer) and the gyro (it tilts the pointer): none of
    // them may reach the game, because at the walk no setting is being felt. The
    // reported leak: a patch that maps the right stick to a mouse aimed the game
    // every time the overlay's pointer was steered.
    #[test]
    fn walking_the_overlay_keeps_its_own_inputs_from_the_game() {
        let r = nav_reserved_pins(false, false, ControlInput::LeftStick, PinFelt::default());
        for pin in [
            "dpad_up", "dpad", "left_stick", "left_stick_x", "right_stick", "right_stick_x",
            "right_stick_y", "gyro_x", "gyro_y", "btn_south", "btn_east", "btn_north",
            "btn_west", "right_trigger",
        ] {
            assert!(r.contains(&pin), "{pin} leaks while walking the overlay");
        }
        // The mechanism behind that is the felt set, and at the walk the caller
        // reports an empty one: nothing is being tweaked, so nothing is felt, and the
        // pointer owns the stick and the tilt. Hand the rule a felt gyro and it hands
        // the tilt to the game, exactly as the editing arms do — while the walk's
        // pointer keeps the right stick, being the only place it can come from.
        let r = nav_reserved_pins(
            false,
            false,
            ControlInput::LeftStick,
            PinFelt { rs: true, ls: false, gyro: true },
        );
        assert!(!r.contains(&"gyro_y"), "a felt tilt goes to the game");
        assert!(r.contains(&"right_stick"), "the walking pointer is the stick's own job");
    }

    // Editing takes a stick, and that stick is the overlay's. Which one, and who
    // steers the pointer, follows what the pin feels on:
    //   * felt on the LEFT stick  → the right edits (kept back), the left is felt;
    //   * felt on the RIGHT stick → the right is the game's output to be felt, and
    //     the LEFT one leads the cursor (so it is the one kept back);
    //   * felt on nothing         → the right leads the cursor, the left edits;
    //   * felt on BOTH sticks     → the d-pad edits, both are felt, and the pointer
    //     rests with neither - and resting, it asks for the gyro either.
    // The gyro joins the pointer wherever the pin does not feel it.
    #[test]
    fn an_editor_takes_only_the_stick_it_drives() {
        let felt = |rs: bool, ls: bool, gyro: bool| PinFelt { rs, ls, gyro };
        // A curve on the left stick: the right stick edits, the left is felt.
        let r = nav_reserved_pins(false, true, ControlInput::RightStick, felt(false, true, false));
        assert!(r.contains(&"right_stick") && !r.contains(&"left_stick"));
        assert!(!r.contains(&"left_trigger"), "the triggers are the game's while an editor is open");
        // A curve on the RIGHT stick, and RWS's stick aim: the right stick is the
        // game's to be felt, so the left one is the pointer - and the left one is
        // what stays home.
        let r = nav_reserved_pins(false, true, ControlInput::LeftStick, felt(true, false, false));
        assert!(r.contains(&"left_stick"), "the left stick steers the pointer here");
        assert!(
            !r.contains(&"right_stick") && !r.contains(&"right_stick_y"),
            "the setting is felt on the right stick: passing it is the whole point",
        );
        assert!(r.contains(&"gyro_y"), "and the pointer tilts, because this pin is not felt on the gyro");
        // A row felt on the gyro (RWS's rotation, a curve on the gyro): the right
        // stick is free to be the pointer, and the gyro is the game's to feel with -
        // so the pointer drops its tilt term there.
        let r = nav_reserved_pins(false, true, ControlInput::LeftStick, felt(false, false, true));
        assert!(r.contains(&"left_stick") && r.contains(&"right_stick"), "the editor's stick and the cursor's");
        for pin in ["gyro_x", "gyro_y", "gyro_z"] {
            assert!(!r.contains(&pin), "{pin} is what this pin is felt on: the game keeps it");
        }
        // A knob, felt on nothing: the pointer owns the tilt, and nothing else of the
        // pad is taken from the game.
        let r = nav_reserved_pins(false, true, ControlInput::LeftStick, felt(false, false, false));
        assert!(r.contains(&"gyro_y"), "tilting steers the pointer, so the game keeps still");
        assert!(!r.contains(&"accel_x"), "and nothing else of the pad: the patch keeps being felt");
        // Both sticks routed: the d-pad edits, both sticks are felt, and the pointer
        // rests - taking the gyro with it.
        let r = nav_reserved_pins(false, true, ControlInput::Dpad, felt(true, true, false));
        assert!(r.contains(&"dpad_left"), "the d-pad is the editor here");
        assert!(
            !r.contains(&"left_stick") && !r.contains(&"right_stick"),
            "both sticks are the game's, and the pointer rests with neither",
        );
        assert!(!r.contains(&"gyro_y"), "a resting pointer does not claim the tilt either");
    }

    // A calibration sweep measures the stick and the pad's turn, so they reach the
    // game; only its Finish and Cancel are kept back - gyro included.
    #[test]
    fn a_calibration_sweep_keeps_only_finish_and_cancel() {
        assert_eq!(
            nav_reserved_pins(true, false, ControlInput::LeftStick, PinFelt::default()),
            vec!["btn_south", "btn_east"],
        );
    }

    // The calibration widget is one button with no fields: it has to be a target anyway,
    // or the pad walks past the one widget that needs it.
    #[test]
    fn the_calibration_widget_is_a_pad_target() {
        assert!(crate::app::FlexInputApp::elem_is_nav_target("processing.rws", crate::rws_cal::ELEMENT));
    }
}
