//! Gamepad-nav driving of the Remapper family (Remapper / Map Action /
//! Lean): card selection and glow, per-card accessors, and header-field
//! editing of an entered mapping card.

use super::*;

/// Paint the mapping-card selection glow from the pass-stamped rect channels the
/// remapper/TZ body published this frame. Viewport-agnostic: it reads only ctx
/// temps and paints on whichever `ctx`'s foreground layer you hand it — the main
/// window's Easy body (via [`draw_requested_card_glow`]) or the config-overlay
/// viewport. `inner` is the mapping node; `scope` its mappings key
/// (`"mappings"` / `"zone_maps"` / `"lean_*"`); `host` the layer the body renders
/// in, so what covers the body covers the glow too. `view` is the part of the
/// screen the body shows (the Easy body's panel): nothing paints outside it, so a
/// card scrolled out of the body takes its glow with it instead of leaving it
/// over the preset bar or the I/O panel.
///
/// Call it AFTER the body has rendered this pass: the rects are the ones it just
/// published, so the ring sits on the card even while the body scrolls.
pub(crate) fn draw_remap_card_glow(
    ctx: &egui::Context,
    outer_id: egui_snarl::NodeId,
    inner: egui_snarl::NodeId,
    scope: &str,
    host: egui::LayerId,
    view: egui::Rect,
) {
    let cur_pass = ctx.cumulative_pass_nr();
    // The rect channels are per viewport: this one's copy of the body.
    let vp = ctx.viewport_id();
    let accent = crate::widgets::NavHighlightStyle::of(ctx).accent;
    // The action-button glow is clipped to the view (the action row scrolls out
    // with the body like any other row); the card glow below also re-clips to the
    // card-list viewport so a card scrolled partly out is cropped at its edge.
    let view = view.intersect(ctx.content_rect());
    let painter = crate::widgets::nav_highlight_painter(
        ctx, egui::Id::new(("gp_nav_remap_card_glow", outer_id.0)), host, view);
    let ring = |rect: egui::Rect, round: f32, peak: f32, max_grow: f32| {
        crate::widgets::paint_nav_bloom(&painter, rect, accent, round, peak, max_grow, 6, 2.0, 1.0, 2.0);
    };

    // Card glow (selected/entered card + focused header field). Extend the
    // ring to also enclose the response-curve section (published separately)
    // so the header + its expanded curve read as ONE bordered card, not two.
    // Clip it to the card-list viewport so a tall expanded card scrolled partly
    // out of view has its ring cropped at the visible edge, not spilling past.
    if let Some((pass, card, field, entered)) = ctx.data(|d|
        d.get_temp::<(u64, egui::Rect, Option<egui::Rect>, bool)>(
            egui::Id::new(("gp_nav_remap_card_rects", vp, inner.0, scope))))
    {
        if cur_pass.saturating_sub(pass) <= 2 {
            let mut whole = card;
            if let Some((sp, sect)) = ctx.data(|d| d.get_temp::<(u64, egui::Rect)>(
                egui::Id::new(("gp_nav_card_section_rect", vp, inner.0, scope))))
            {
                // Only union when the section actually butts the bottom of THIS
                // card (flush, 0-gap) — rejects a rect left over from a
                // previously-selected card before its owner stops publishing.
                if cur_pass.saturating_sub(sp) <= 2 && sect.is_finite()
                    && (sect.top() - card.bottom()).abs() < 6.0
                {
                    whole = whole.union(sect);
                }
            }
            let list_view = ctx.data(|d| d.get_temp::<(u64, egui::Rect, f32)>(
                    egui::Id::new(("gp_nav_remap_viewport", vp, inner.0, scope))))
                .filter(|(p, r, _)| cur_pass.saturating_sub(*p) <= 2 && r.is_finite())
                .map(|(_, r, _)| r.intersect(view));
            let clipped = list_view.map(|r| painter.with_clip_rect(r));
            let cp = clipped.as_ref().unwrap_or(&painter);
            let shown = list_view.unwrap_or(view);
            let ring_c = |rect: egui::Rect, round: f32, peak: f32, max_grow: f32| {
                crate::widgets::paint_nav_bloom(cp, rect, accent, round, peak, max_grow, 6, 2.0, 1.0, 2.0);
            };
            ring_c(whole, 5.0, if entered { 130.0 } else { 90.0 }, 7.0);
            if entered {
                if let Some(fr) = field { ring_c(fr, 4.0, 160.0, 6.0); }
            }
            // What the focused option does, as its hover tooltip says it — while
            // that option is on screen. A tooltip isn't clipped, so one for a
            // field scrolled out of view would hang over whatever is there.
            let tip = ctx.data(|d| d.get_temp::<(u64, String)>(
                    egui::Id::new(("gp_nav_remap_card_tip", vp, inner.0, scope))))
                .filter(|(p, t)| cur_pass.saturating_sub(*p) <= 2 && !t.is_empty())
                .map(|(_, t)| t);
            let field = field.filter(|fr| fr.intersect(shown).is_positive());
            if let (true, Some(fr), Some(tip)) = (entered, field, tip) {
                let mut tp = ctx.layer_painter(crate::widgets::nav_glow_layer(ctx,
                    egui::Order::Tooltip, egui::Id::new(("gp_nav_remap_card_tip", outer_id.0)), host));
                tp.multiply_opacity(crate::widgets::nav_highlight_alpha(ctx));
                let galley = tp.layout(tip, crate::settings::ui_font(12.0),
                    egui::Color32::WHITE, 320.0);
                let screen = ctx.content_rect();
                let mut pos = fr.left_bottom() + egui::vec2(0.0, 8.0);
                pos.x = pos.x.min(screen.right() - galley.size().x - 8.0).max(screen.left() + 8.0);
                if pos.y + galley.size().y > screen.bottom() - 8.0 {
                    pos.y = fr.top() - 8.0 - galley.size().y;
                }
                let bg = egui::Rect::from_min_size(pos, galley.size()).expand(5.0);
                tp.rect_filled(bg, 4.0, egui::Color32::from_black_alpha(235));
                tp.rect_stroke(bg, 4.0, egui::Stroke::new(1.0_f32, accent), egui::StrokeKind::Outside);
                tp.galley(pos, galley, egui::Color32::WHITE);
            }
        }
    }

    // Action-button glow (Learn / Special / Add) when an action is focused. The
    // action index is nav-published, so gate it against the viewport-agnostic nav
    // pass (the rect channels below stay same-viewport on `cur_pass`).
    let act_sel: Option<usize> = ctx.data(|d|
        d.get_temp::<(u64, usize)>(egui::Id::new(("gp_nav_remap_action", inner.0, scope))))
        .filter(|(p, _)| crate::widgets::nav_pass_matches(ctx, *p))
        .map(|(_, i)| i)
        .filter(|i| *i != usize::MAX);
    if let Some(ai) = act_sel {
        if let Some((pass, rects)) = ctx.data(|d|
            d.get_temp::<(u64, Vec<egui::Rect>)>(egui::Id::new(("gp_nav_action_rects", vp, inner.0, scope))))
        {
            if cur_pass.saturating_sub(pass) <= 2 {
                if let Some(rect) = rects.get(ai) { ring(*rect, 4.0, 130.0, 6.0); }
            }
        }
    }
}

/// Ctx-data slot of this pass's mapping-card glow request for the Easy body of
/// `outer`: `(pass, inner node, mappings key)`.
fn card_glow_req_id(outer: egui_snarl::NodeId) -> egui::Id {
    egui::Id::new(("gp_nav_card_glow_req", outer.0))
}

/// Ask for the glow on the card list of `inner` (`scope` its mappings key) on the
/// Easy body of `outer`, this pass.
pub(crate) fn request_card_glow(
    ctx: &egui::Context,
    outer: egui_snarl::NodeId,
    inner: egui_snarl::NodeId,
    scope: &'static str,
) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(card_glow_req_id(outer), (pass, inner.0, scope)));
}

/// The mapping-card glow nav asked for on the Easy body of `outer` this pass.
fn card_glow_req(ctx: &egui::Context, outer: egui_snarl::NodeId) -> Option<(egui_snarl::NodeId, &'static str)> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(u64, usize, &'static str)>(card_glow_req_id(outer)))
        .filter(|(p, _, _)| *p == pass)
        .map(|(_, inner, scope)| (egui_snarl::NodeId(inner), scope))
}

/// Paint the mapping-card glow nav asked for (`nav_request_remap_card_glow`) on
/// the Easy body of `outer`, from the rects the body published THIS pass. The
/// body calls it after rendering, clipped to the `view` it shows.
pub(crate) fn draw_requested_card_glow(
    ctx: &egui::Context,
    outer: egui_snarl::NodeId,
    host: egui::LayerId,
    view: egui::Rect,
) {
    if let Some((inner, scope)) = card_glow_req(ctx, outer) {
        draw_remap_card_glow(ctx, outer, inner, scope, host, view);
    }
}

/// Where the focus is inside a card list the Easy body of `outer` shows, in
/// global coordinates, for the body to keep in view: the focused action button,
/// else the entered card's focused field, else the selected card (with the curve
/// section under it while one of its fields is the focus). Read after the body
/// has rendered this pass; `None` when nav isn't in a card list.
pub(crate) fn nav_card_focus_rect(ctx: &egui::Context, outer: egui_snarl::NodeId) -> Option<egui::Rect> {
    let (inner, scope) = card_glow_req(ctx, outer)?;
    let pass = ctx.cumulative_pass_nr();
    let vp = ctx.viewport_id();
    let fresh = |p: u64| pass.saturating_sub(p) <= 2;
    let action = ctx.data(|d|
        d.get_temp::<(u64, usize)>(egui::Id::new(("gp_nav_remap_action", inner.0, scope))))
        .filter(|(p, _)| crate::widgets::nav_pass_matches(ctx, *p))
        .map(|(_, i)| i)
        .filter(|i| *i != usize::MAX);
    if let Some(ai) = action {
        return ctx.data(|d| d.get_temp::<(u64, Vec<egui::Rect>)>(
                egui::Id::new(("gp_nav_action_rects", vp, inner.0, scope))))
            .filter(|(p, _)| fresh(*p))
            .and_then(|(_, rects)| rects.get(ai).copied());
    }
    let (p, card, field, entered) = ctx.data(|d|
        d.get_temp::<(u64, egui::Rect, Option<egui::Rect>, bool)>(
            egui::Id::new(("gp_nav_remap_card_rects", vp, inner.0, scope))))?;
    if !fresh(p) || !card.is_finite() {
        return None;
    }
    if entered {
        if let Some(fr) = field {
            return Some(fr);
        }
        // A focused field the card doesn't own a rect for lives in the curve
        // section under it.
        let section = ctx.data(|d| d.get_temp::<(u64, egui::Rect)>(
                egui::Id::new(("gp_nav_card_section_rect", vp, inner.0, scope))))
            .filter(|(sp, r)| fresh(*sp) && r.is_finite() && (r.top() - card.bottom()).abs() < 6.0)
            .map(|(_, r)| r);
        if let Some(sect) = section {
            return Some(card.union(sect));
        }
    }
    Some(card)
}

impl FlexInputApp {

    /// Ask for the mapping-card selection glow on the Easy body this pass. The
    /// body paints it after it renders (`draw_requested_card_glow`), from the
    /// rects it publishes as it goes: painted here, before the body, the ring sat
    /// where the card was LAST frame, a frame behind every scroll. Painting from
    /// inside the body's child layer instead deadlocks epaint's graphics lock.
    pub(crate) fn nav_request_remap_card_glow(&self, ctx: &egui::Context, outer_id: egui_snarl::NodeId) {
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return; };
        let scope = self.nav_remap_mappings_key(outer_id);
        request_card_glow(ctx, outer_id, inner, scope);
    }

    /// Mappings array key for the selected remapper-family node. Remapper /
    /// Map Action / Combiner use `"mappings"`; gyro lean sections use
    /// `"lean_left"` / `"lean_right"` keyed by the pinned element id.
    pub(crate) fn nav_remap_mappings_key(&self, outer_id: egui_snarl::NodeId) -> &'static str {
        match self.nav_selected_element(outer_id).as_ref().map(|(m, e)| (m.as_str(), e.as_str())) {
            Some((_, "lean_left")) => "lean_left",
            Some((_, "lean_right")) => "lean_right",
            // Touch Zones AND Virtual Menu cards live in `zone_maps`. Routing them
            // through the same key lets the shared Remapper card machinery (glow,
            // scroll, field editing) operate on them unchanged. (Missing the menu
            // case published the selection highlight under the wrong scope, so the
            // menu's card glow never matched — the recurring "no highlight" report.)
            Some(("module.touch_zones", "cards")) | Some(("module.menu", "cards"))
            | Some(("module.area_mapper", "cards")) => "zone_maps",
            _ => "mappings",
        }
    }

    /// Number of mapping cards in the selected remapper-family widget.
    pub(crate) fn nav_remap_card_count(&self, outer_id: egui_snarl::NodeId) -> usize {
        let key = self.nav_remap_mappings_key(outer_id);
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return 0; };
        let canvas = &self.tabs[self.active_tab].canvas;
        nav_scope(&canvas.snarl, outer_id)
            .and_then(|sp| sp.get_node(inner))
            .and_then(|node| node.params.get(key).and_then(|v| v.as_array()))
            .map(|a| a.len()).unwrap_or(0)
    }

    /// Mutable access to the selected node's mappings array, runs `f` on it, and
    /// returns whether `f` reported a change (writing back only then).
    pub(crate) fn nav_remap_with_mappings<F>(&mut self, outer_id: egui_snarl::NodeId, f: F) -> bool
    where F: FnOnce(&mut Vec<serde_json::Value>) -> bool {
        let key = self.nav_remap_mappings_key(outer_id);
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return false; };
        let canvas = &mut self.tabs[self.active_tab].canvas;
        let Some(sp) = nav_scope_mut(&mut canvas.snarl, outer_id) else { return false; };
        let Some(node) = sp.get_node_mut(inner) else { return false; };
        let mut arr = node.params.get(key).and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let changed = f(&mut arr);
        if changed {
            node.params.insert(key.to_string(), serde_json::Value::Array(arr));
        }
        changed
    }

    /// Mutate card `idx` as an object map, UPGRADING a legacy `Array<String>`
    /// entry (Map Action's old format) to `{ in: [strings] }` first so the edit
    /// lands. Without this, press-mode / toggle edits on never-yet-edited Map
    /// Action cards silently no-op (the entry isn't an object). Returns whether
    /// `f` reported a change.
    pub(crate) fn nav_remap_card_obj_mut<F>(&mut self, outer_id: egui_snarl::NodeId, idx: usize, f: F) -> bool
    where F: FnOnce(&mut serde_json::Map<String, serde_json::Value>) -> bool {
        self.nav_remap_with_mappings(outer_id, |arr| {
            let Some(slot) = arr.get_mut(idx) else { return false; };
            // Upgrade legacy [strings] → { in: [strings] }.
            if let Some(pins) = slot.as_array().map(|a| a.clone()) {
                let mut obj = serde_json::Map::new();
                obj.insert("in".to_string(), serde_json::Value::Array(pins));
                *slot = serde_json::Value::Object(obj);
            }
            match slot.as_object_mut() {
                Some(m) => f(m),
                None => false,
            }
        })
    }

    /// Read a card's `mode` string (default "down").
    pub(crate) fn nav_remap_card_mode(&self, outer_id: egui_snarl::NodeId, idx: usize) -> Option<String> {
        let key = self.nav_remap_mappings_key(outer_id);
        let inner = self.nav_selected_inner_node(outer_id)?;
        let canvas = &self.tabs[self.active_tab].canvas;
        let arr = nav_scope(&canvas.snarl, outer_id)?.get_node(inner)?.params.get(key)?.as_array()?;
        let m = arr.get(idx)?;
        Some(m.get("mode").and_then(|v| v.as_str()).unwrap_or("down").to_string())
    }

    /// Read a card's bool field (default false).
    pub(crate) fn nav_remap_card_bool(&self, outer_id: egui_snarl::NodeId, idx: usize, key: &str) -> bool {
        let mkey = self.nav_remap_mappings_key(outer_id);
        let Some(inner) = self.nav_selected_inner_node(outer_id) else { return false; };
        let canvas = &self.tabs[self.active_tab].canvas;
        nav_scope(&canvas.snarl, outer_id)
            .and_then(|sp| sp.get_node(inner))
            .and_then(|node| node.params.get(mkey).and_then(|v| v.as_array()))
            .and_then(|a| a.get(idx))
            .and_then(|m| m.get(key).and_then(|v| v.as_bool()))
            .unwrap_or(false)
    }

    pub(crate) fn nav_remap_set_card_bool(&mut self, outer_id: egui_snarl::NodeId, idx: usize, key: &str, val: bool) {
        let key = key.to_string();
        self.nav_remap_card_obj_mut(outer_id, idx, |m| {
            m.insert(key, serde_json::Value::Bool(val));
            true
        });
    }

    /// Delete card `idx`.
    pub(crate) fn nav_remap_delete_card(&mut self, outer_id: egui_snarl::NodeId, idx: usize) -> bool {
        self.nav_remap_with_mappings(outer_id, |arr| {
            if idx < arr.len() { arr.remove(idx); true } else { false }
        })
    }

    /// Reset card `idx` to the default press mode (down) + clear its params.
    pub(crate) fn nav_remap_reset_card(&mut self, outer_id: egui_snarl::NodeId, idx: usize) -> bool {
        self.nav_remap_card_obj_mut(outer_id, idx, |m| {
            let had = m.contains_key("mode") || m.contains_key("window_ms")
                || m.contains_key("sustain") || m.contains_key("turbo")
                || m.contains_key("in_order");
            m.remove("mode");
            m.remove("window_ms");
            m.remove("sustain");
            m.remove("turbo");
            m.remove("in_order");
            had
        })
    }

    /// Press modes in popup order (analog is offered for all remapper-family +
    /// lean widgets, which are the only ones with editable cards). Shared by the
    /// inline cycle and the press-mode picker modal.
    pub(crate) const PRESS_MODES: &'static [&'static str] =
        &["down","short","long","double","on_press","on_release","analog"];

    /// The Remapper's press modes: `PRESS_MODES` plus Sequence (Remapper only —
    /// it matches multi-input chords), listed before Analog as in the card popup.
    pub(crate) const REMAP_PRESS_MODES: &'static [&'static str] =
        &["down","short","long","double","on_press","on_release","sequence","analog"];

    /// The two lists above without Analog, for a card with no analog input to
    /// take a magnitude from (see `flexinput_engine::card_allows_analog_mode`).
    const PRESS_MODES_NO_ANALOG: &'static [&'static str] =
        &["down","short","long","double","on_press","on_release"];
    const REMAP_PRESS_MODES_NO_ANALOG: &'static [&'static str] =
        &["down","short","long","double","on_press","on_release","sequence"];

    /// Whether the selected widget is a Remapper (not Map Action / Lean / Touch
    /// Zones, which share the card machinery).
    pub(crate) fn nav_selected_is_remapper(&self, outer_id: egui_snarl::NodeId) -> bool {
        self.nav_selected_element(outer_id).is_some_and(|(m, _)| m == "module.remapper")
    }

    /// Press modes offered for card `idx` of the selected widget. Sequence only
    /// on a Remapper card with two or more inputs or a single analog input (the
    /// card popup grays it out otherwise; nav just skips it). Analog only when
    /// the card has an analog input — always so for Lean and Touch Zones, whose
    /// input (the lean, the touch) is analog by nature.
    pub(crate) fn nav_press_modes(&self, outer_id: egui_snarl::NodeId, idx: usize) -> &'static [&'static str] {
        let card = self.nav_remap_card_json(outer_id, idx);
        let sequence_ok = card.as_ref()
            .and_then(|m| m.get("in").and_then(|v| v.as_array()).map(|a| match a.as_slice() {
                [only] => only.as_str().is_some_and(flexinput_engine::pin_is_analog_input),
                pins => pins.len() >= 2,
            }))
            .unwrap_or(false);
        let gated = matches!(
            self.nav_selected_module_id(outer_id).as_deref(),
            Some("module.remapper" | "module.map_action")
        );
        let analog_ok = !gated || card.as_ref().is_some_and(flexinput_engine::card_allows_analog_mode);
        match (sequence_ok && self.nav_selected_is_remapper(outer_id), analog_ok) {
            (true, true) => Self::REMAP_PRESS_MODES,
            (true, false) => Self::REMAP_PRESS_MODES_NO_ANALOG,
            (false, true) => Self::PRESS_MODES,
            (false, false) => Self::PRESS_MODES_NO_ANALOG,
        }
    }

    /// A copy of card `idx` as JSON.
    pub(crate) fn nav_remap_card_json(&self, outer_id: egui_snarl::NodeId, idx: usize) -> Option<serde_json::Value> {
        let key = self.nav_remap_mappings_key(outer_id);
        let inner = self.nav_selected_inner_node(outer_id)?;
        let canvas = &self.tabs[self.active_tab].canvas;
        nav_scope(&canvas.snarl, outer_id)?.get_node(inner)?.params.get(key)?.as_array()?.get(idx).cloned()
    }

    /// Set card `idx`'s press mode to `mode` directly, applying the same
    /// default-param fixups the renderer's popup does.
    pub(crate) fn nav_remap_set_mode(&mut self, outer_id: egui_snarl::NodeId, idx: usize, mode: &str) {
        let mode = mode.to_string();
        self.nav_remap_card_obj_mut(outer_id, idx, |m| {
            if mode == "down" {
                m.remove("mode");
                m.remove("window_ms");
                m.remove("sustain");
            } else {
                m.insert("mode".into(), serde_json::Value::String(mode.clone()));
                if !m.contains_key("window_ms") {
                    m.insert("window_ms".into(), serde_json::json!(200.0));
                }
            }
            true
        });
    }

    /// Cycle card `idx`'s press mode by `dir`, applying the same default-param
    /// fixups the card renderer's popup does (down clears window_ms/sustain;
    /// other modes seed window_ms). Mirrors the analog availability rule.
    pub(crate) fn nav_remap_cycle_mode(&mut self, outer_id: egui_snarl::NodeId, idx: usize, dir: i32) {
        let modes = self.nav_press_modes(outer_id, idx);
        self.nav_remap_card_obj_mut(outer_id, idx, |m| {
            let cur = m.get("mode").and_then(|v| v.as_str()).unwrap_or("down");
            let ci = modes.iter().position(|x| *x == cur).unwrap_or(0) as i32;
            let next = modes[(ci + dir).rem_euclid(modes.len() as i32) as usize];
            if next == "down" {
                m.remove("mode");
                m.remove("window_ms");
                m.remove("sustain");
            } else {
                m.insert("mode".into(), serde_json::Value::String(next.to_string()));
                if !m.contains_key("window_ms") {
                    m.insert("window_ms".into(), serde_json::json!(200.0));
                }
            }
            true
        });
    }

    /// Nudge card `idx`'s `window_ms` by `delta`, clamped to 10..5000.
    pub(crate) fn nav_remap_nudge_window(&mut self, outer_id: egui_snarl::NodeId, idx: usize, delta: f32) {
        self.nav_remap_card_obj_mut(outer_id, idx, |m| {
            let cur = m.get("window_ms").and_then(|v| v.as_f64()).unwrap_or(200.0) as f32;
            let next = (cur + delta).clamp(1.0, 5000.0);
            m.insert("window_ms".into(), serde_json::json!(next as f64));
            true
        });
    }

    // ── Touch Zones line editing (gamepad nav) ───────────────────────────────
    // Easy-mode-only: operates on the pinned "field" element of a Touch Zones
    // node in the tab-canvas sub-patch. Ports mode is MOVE-ONLY (dividers carry
    // typed wiring); mapping mode also allows add/remove.

    /// Param key for a field's interior-edge array (`col_edges`/`row_edges` for
    /// field 0, suffixed for field N) — matches the viewer/eval convention.
    pub(crate) fn tz_edge_key(field: usize, which: &str) -> String {
        if field == 0 { which.to_string() } else { format!("{which}{field}") }
    }

    /// Read a Touch Zones inner node's interior-edge array from the tab-canvas
    /// sub-patch (where gamepad nav operates on the body).
    pub(crate) fn tz_edges(&self, outer: egui_snarl::NodeId, inner: egui_snarl::NodeId,
        field: usize, which: &str) -> Vec<f32>
    {
        let key = Self::tz_edge_key(field, which);
        nav_scope(&self.tabs[self.active_tab].canvas.snarl, outer)
            .and_then(|sp| sp.get_node(inner))
            .and_then(|n| n.params.get(&key).and_then(|v| v.as_array()))
            .map(|a| a.iter().filter_map(|x| x.as_f64().map(|f| f as f32)).collect())
            .unwrap_or_default()
    }

    /// Overwrite a field's interior-edge array (kept sorted by the caller). The
    /// engine reads the tab-canvas snarl each frame, so the change is live; the
    /// undo baseline snapshotted on enter is committed on exit.
    pub(crate) fn tz_set_edges(&mut self, outer: egui_snarl::NodeId, inner: egui_snarl::NodeId,
        field: usize, which: &str, vals: &[f32])
    {
        let key = Self::tz_edge_key(field, which);
        if let Some(sp) = nav_scope_mut(&mut self.tabs[self.active_tab].canvas.snarl, outer)
        {
            if let Some(node) = sp.get_node_mut(inner) {
                node.params.insert(key, serde_json::Value::Array(
                    vals.iter().map(|v| serde_json::json!(*v as f64)).collect()));
            }
        }
    }

    /// Mapping mode allows add/remove of dividers (no typed wiring to break);
    /// ports mode is move-only.
    pub(crate) fn tz_is_mapping(&self, outer: egui_snarl::NodeId, inner: egui_snarl::NodeId) -> bool {
        nav_scope(&self.tabs[self.active_tab].canvas.snarl, outer)
            .and_then(|sp| sp.get_node(inner))
            .and_then(|n| n.params.get("zone_mode").and_then(|v| v.as_str()))
            == Some("mapping")
    }

    /// Number of pads (2 in split mode, else 1).
    pub(crate) fn tz_n_fields(&self, outer: egui_snarl::NodeId, inner: egui_snarl::NodeId) -> usize {
        let split = nav_scope(&self.tabs[self.active_tab].canvas.snarl, outer)
            .and_then(|sp| sp.get_node(inner))
            .and_then(|n| n.params.get("field_mode").and_then(|v| v.as_str())) == Some("split");
        if split { 2 } else { 1 }
    }

    // ── Mapping-mode (BSP-tree) divider nav ──────────────────────────────────
    // Mapping mode draws dividers from the zone TREE, not the grid edge arrays, so
    // the gamepad line editor drives the tree by divider PATH. (axis, tz_line) index
    // per-axis into `dividers()` order, matching the renderer's per-axis numbering.

    /// Tree dividers for a field as (axis 0=V/1=H, pos, lo, hi, path), `dividers()`
    /// order preserved so the Nth of an axis matches the renderer's Nth.
    pub(crate) fn tz_tree_divs(&self, outer: egui_snarl::NodeId, inner: egui_snarl::NodeId, field: usize)
        -> Vec<(u8, f32, f32, f32, Vec<u8>)>
    {
        let Some(sp) = nav_scope(&self.tabs[self.active_tab].canvas.snarl, outer) else { return Vec::new(); };
        crate::canvas::viewer::tz_field_tree(sp, inner, field).dividers().into_iter()
            .map(|d| (
                if d.axis == flexinput_core::touchzones::Axis::V { 0u8 } else { 1u8 },
                d.pos, d.lo, d.hi, d.path,
            )).collect()
    }

    /// Count of tree dividers of `axis` (0=V, 1=H) in the field.
    pub(crate) fn tz_tree_axis_len(&self, outer: egui_snarl::NodeId, inner: egui_snarl::NodeId,
        field: usize, axis: u8) -> usize
    {
        self.tz_tree_divs(outer, inner, field).iter().filter(|d| d.0 == axis).count()
    }

    /// The currently-focused tree divider (tz_axis + tz_line): (pos, lo, hi, path).
    pub(crate) fn tz_tree_sel(&self, outer: egui_snarl::NodeId, inner: egui_snarl::NodeId, field: usize)
        -> Option<(f32, f32, f32, Vec<u8>)>
    {
        let axis = self.gamepad_nav.tz_axis;
        self.tz_tree_divs(outer, inner, field).into_iter()
            .filter(|d| d.0 == axis).nth(self.gamepad_nav.tz_line)
            .map(|d| (d.1, d.2, d.3, d.4))
    }

    /// Set the tree divider at `path` to absolute `t`, writing the tree back.
    pub(crate) fn tz_tree_set_t(&mut self, outer: egui_snarl::NodeId, inner: egui_snarl::NodeId,
        field: usize, path: &[u8], t: f32)
    {
        if let Some(sp) = nav_scope_mut(&mut self.tabs[self.active_tab].canvas.snarl, outer)
        {
            let mut tree = crate::canvas::viewer::tz_field_tree(sp, inner, field);
            if tree.set_divider_t(path, t) {
                crate::canvas::viewer::tz_set_field_tree(sp, inner, field, &tree);
            }
        }
    }

    /// Remove/merge the tree divider at `path` (raises the mapped-zone confirm popup
    /// when the merged zones carry cards — same as the mouse "−").
    pub(crate) fn tz_tree_remove(&mut self, outer: egui_snarl::NodeId, inner: egui_snarl::NodeId,
        field: usize, path: &[u8])
    {
        if let Some(sp) = nav_scope_mut(&mut self.tabs[self.active_tab].canvas.snarl, outer)
        {
            let tree = crate::canvas::viewer::tz_field_tree(sp, inner, field);
            crate::canvas::viewer::tz_request_or_apply_merge(sp, inner, field, &tree, path);
        }
    }

    /// Subdivide the currently-selected zone along `axis` (gamepad "add"), the new
    /// cell on the high side — same primitive as the mouse "+".
    pub(crate) fn tz_tree_add(&mut self, outer: egui_snarl::NodeId, inner: egui_snarl::NodeId,
        field: usize, axis: flexinput_core::touchzones::Axis)
    {
        let zone = nav_scope(&self.tabs[self.active_tab].canvas.snarl, outer).and_then(|sp| sp.get_node(inner))
            .and_then(|n| n.params.get("sel_zone").and_then(|v| v.as_u64())).unwrap_or(0) as u32;
        if let Some(sp) = nav_scope_mut(&mut self.tabs[self.active_tab].canvas.snarl, outer)
        {
            let tree = crate::canvas::viewer::tz_field_tree(sp, inner, field);
            if let Some([x0, y0, x1, y1]) = tree.zone_rect(zone) {
                let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
                crate::canvas::viewer::tz_subdivide_at(sp, inner, field, cx, cy, axis, false);
            }
        }
    }

    /// One nav frame held inert for a live mapping capture (see the hold in
    /// `run_gamepad_nav`). Acts on nothing, but keeps edge state current so no
    /// press made during the capture fires once nav resumes, and keeps the
    /// focused widget's highlight alive so the user still sees what they're
    /// learning into.
    pub(crate) fn nav_hold_for_capture(
        &mut self,
        ctx: &egui::Context,
        nav: &crate::gamepad_nav::NavInput,
        config_visible: bool,
    ) {
        use crate::gamepad_nav::EditLevel;
        let gn = &mut self.gamepad_nav;
        gn.prev_pressed = nav.pressed.clone();
        gn.prev_lt = nav.lt_down;
        gn.prev_rt = nav.rt_down;
        gn.start_down_at = None;
        gn.repeat_dir = None;
        gn.repeat_accum = 0.0;

        let outer = if config_visible {
            gn.config_nav_sel.as_ref().map(|(o, _, _)| *o)
        } else {
            self.nav_active_subpatch_id()
        };
        if let Some(outer_id) = outer {
            if let Some(inner) = self.nav_selected_inner_node(outer_id) {
                match self.gamepad_nav.edit_level {
                    EditLevel::RemapScroll | EditLevel::RemapCard | EditLevel::RemapMove => {
                        self.nav_publish_remap_selection(ctx, outer_id, inner);
                    }
                    EditLevel::TzCards => {
                        let phase = self.picker_target_param_str(&nav_path(outer_id), inner, "_tz_phase")
                            .unwrap_or_else(|| "idle".into());
                        self.nav_tz_publish_selection(ctx, outer_id, inner, &phase);
                    }
                    _ => {}
                }
            }
            // The config overlay draws its own glow from app state on its layer.
            if !config_visible {
                self.nav_publish_subpatch_glow(ctx, outer_id);
            }
        }
        ctx.request_repaint();
    }

    /// Drive a remapper-family widget the user has ENTERED (RemapScroll level):
    /// up/down moves the SELECTED CARD, North resets it (or arms Learn when the
    /// list is empty), West deletes it, South ENTERS it (`RemapCard`), LT/RT
    /// cycle the filter, East exits. The selected card is published for the body
    /// to glow + auto-scroll into view.
    pub(crate) fn nav_drive_remapper(
        &mut self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
        nav: &crate::gamepad_nav::NavInput,
        _dt: f32,
        step_dir: Option<crate::gamepad_nav::NavDir>,
        rt_rising: bool,
        lt_rising: bool,
    ) {
        use crate::gamepad_nav::{EditLevel, NavDir};
        let Some(inner) = self.nav_selected_inner_node(outer_id) else {
            self.gamepad_nav.edit_level = EditLevel::Widget;
            return;
        };

        // While capture is ARMED or IN PROGRESS (the user pressed Learn), the
        // nav driver goes INERT for this device so the raw button/combo reaches
        // the capture machine instead of being eaten as navigation. Capture
        // latches on release inside the body; we resume once it leaves the
        // capturing/learning phases (and the arm clears). Selection is still
        // published so the glow persists.
        // Inert ONLY while a nav-mode capture is actually ARMED. The arm now
        // persists through the whole chord (it clears on latch, not at capture
        // start), so `armed` alone covers the entire capture window. We must NOT
        // gate on phase=="capturing" alone — Map Action auto-sits in "capturing"
        // whenever wired, so doing so would block East/South forever (the user's
        // "stuck in Map Action" bug).
        // Lean sections arm via side-scoped `_lean_<side>_armed`; everything else
        // via `_nav_capture_armed`.
        // (The body's `hold_nav_for_capture` stamp holds ALL of nav — tabs,
        // Alt-Tab, undo… — from the frame after arming; this local check covers
        // the arming frame itself, before the first stamp lands.)
        let armed_key = match self.nav_lean_side(outer_id) {
            Some("left") => "_lean_left_armed",
            Some("right") => "_lean_right_armed",
            _ => "_nav_capture_armed",
        };
        let armed = self.get_subpatch_param_bool(outer_id, inner, armed_key).unwrap_or(false);
        if armed {
            self.nav_publish_remap_selection(ctx, outer_id, inner);
            ctx.request_repaint();
            return;
        }

        // East exits the widget (only when not mid-capture).
        if nav.is_rising("btn_east") {
            self.gamepad_nav.edit_level = EditLevel::Widget;
            return;
        }

        // LT/RT cycle the mapping filter.
        if rt_rising || lt_rising {
            let dir = if rt_rising { 1 } else { -1 };
            crate::canvas::viewer::nav_cycle_remapper_filter(ctx, inner.0, dir);
        }

        // Two navigation rows:
        //   • the ACTION row (Learn / Special / Add) — navigated LEFT/RIGHT,
        //     since the buttons sit side-by-side; cursor 0..n_actions.
        //   • the CARD list below it — navigated UP/DOWN; cursor n_actions..total.
        // Up from the first card lands on the action row (keeping the horizontal
        // sub-index where possible); Down from the action row lands on the first
        // card. South activates the focused item; West deletes a focused card.
        let actions = self.nav_remap_action_items(outer_id, inner);
        let n_actions = actions.len();
        let count = self.nav_remap_card_count(outer_id);
        let total = n_actions + count;
        if total == 0 { return; }
        if self.gamepad_nav.card_index >= total { self.gamepad_nav.card_index = total - 1; }

        let cur = self.gamepad_nav.card_index;
        let on_actions = cur < n_actions;

        // Select / Start (claimed for the sides this list's cards have —
        // `nav_claimed_buttons`): the picker on the focused card's input /
        // output, or on the draft's from the action row.
        if let Some(stage) = self.nav_card_picker_press(outer_id, nav) {
            let card = (!on_actions).then(|| cur - n_actions);
            self.nav_open_card_picker(outer_id, inner, card, stage);
            ctx.request_repaint();
            return;
        }

        // LB / RB jump between the action row - which stays at the top while the cards
        // scroll under it - and the cards: to the card you were last on, and back up.
        let last_card_id = egui::Id::new(("gp_nav_remap_last_card", inner.0));
        let bump = (nav.is_rising("btn_lb") || nav.is_rising("btn_rb")) && n_actions > 0 && count > 0;
        let new_cur = if bump {
            if on_actions {
                let last: usize = ctx.data(|d| d.get_temp(last_card_id)).unwrap_or(n_actions);
                last.max(n_actions).min(total - 1)
            } else {
                ctx.data_mut(|d| d.insert_temp(last_card_id, cur));
                0
            }
        } else { match step_dir {
            Some(NavDir::Left) if on_actions => cur.saturating_sub(1),
            Some(NavDir::Right) if on_actions => (cur + 1).min(n_actions.saturating_sub(1)),
            // Down: from the action row → first card; within cards → next card.
            Some(NavDir::Down) => {
                if on_actions { n_actions.min(total - 1) }
                else { (cur + 1).min(total - 1) }
            }
            // Up: within cards → prev card; from the first card → action row.
            Some(NavDir::Up) => {
                if on_actions { cur } // already at the top row
                else if cur == n_actions { if n_actions > 0 { 0 } else { cur } }
                else { cur - 1 }
            }
            _ => cur,
        } };
        self.gamepad_nav.card_index = new_cur;
        let sel = new_cur;

        if sel < n_actions {
            // A card's South press doesn't follow the focus up here.
            self.gamepad_nav.card_south_hold = None;
            // An action button/dropdown is focused → South activates it.
            if nav.is_rising("btn_south") {
                let action = actions[sel];
                // Special (Remapper or Lean) opens the virtual KB/M picker
                // instead of the mouse-only ComboBox. The picker writes its chord
                // into the widget's draft param — `draft_output` for the
                // Remapper, `_lean_<side>_draft` for a Lean section.
                let lean_draft = match action {
                    "_nav_act_special_left" => Some("_lean_left_draft"),
                    "_nav_act_special_right" => Some("_lean_right_draft"),
                    _ => None,
                };
                if action == "_nav_act_special" || lean_draft.is_some() {
                    use crate::canvas::viewer::SpecialPickerRequest;
                    let path = nav_path(outer_id);
                    let req = if let Some(draft) = lean_draft {
                        SpecialPickerRequest {
                            inner,
                            path,
                            draft_key: draft.to_string(),
                            phase_key: Some(draft.replace("_draft", "_phase")),
                            ..Default::default()
                        }
                    } else if self.nav_selected_module_id(outer_id).as_deref() == Some("module.map_action") {
                        SpecialPickerRequest::map_action(inner, path)
                    } else {
                        SpecialPickerRequest::remapper(inner, path, &self.nav_remap_phase(outer_id, inner))
                    };
                    // When the config overlay owns nav (config_nav_sel set), draw
                    // the picker in its own always-on-top viewport over the game,
                    // not the main window (which is behind the game).
                    let viewport = self.gamepad_nav.config_nav_sel.is_some()
                        .then(crate::config_overlay::picker_viewport_id);
                    self.open_special_picker(req, viewport);
                } else {
                    self.set_subpatch_param_bool(outer_id, inner, action, true);
                }
                ctx.request_repaint();
            }
        } else {
            // A mapping card is focused.
            let card_idx = sel - n_actions;
            if nav.is_rising("btn_west") {
                self.gamepad_nav.card_south_hold = None;
                let base = self.tabs[self.active_tab].canvas.snapshot_for_undo();
                if self.nav_remap_delete_card(outer_id, card_idx) {
                    self.tabs[self.active_tab].canvas.commit_undo_if_changed(base);
                }
            } else {
                // South: a tap enters the card (on release), a hold picks it
                // up to move it (RemapMove).
                use crate::gamepad_nav::{card_south_step, CardSouth};
                let held = nav.pressed.contains("btn_south");
                let released = !held && self.gamepad_nav.prev_pressed.contains("btn_south");
                let can_move = self.nav_remap_can_move(ctx, outer_id);
                let (act, keep) = card_south_step(self.gamepad_nav.card_south_hold, card_idx,
                    nav.is_rising("btn_south"), held, released, can_move, std::time::Instant::now());
                self.gamepad_nav.card_south_hold = keep;
                match act {
                    CardSouth::Enter => self.nav_remap_enter_card(card_idx, EditLevel::RemapScroll),
                    CardSouth::PickUp => self.nav_remap_pick_up(card_idx, EditLevel::RemapScroll),
                    CardSouth::Wait => {}
                }
            }
        }

        self.nav_publish_remap_selection(ctx, outer_id, inner);
    }

    /// Drive the virtual KB/M picker (modal). `step_dir` is the resolved
    /// dpad/stick direction this frame. South appends the focused pin to the
    /// remapper's `draft_output`; North resets `draft_output`; East closes.
    /// All macro ports defined on the active tab's canvas (including nested
    /// sub-patches), as the display entries the picker / chip renderers use.
    /// Order: canvas traversal order, so the picker cluster stays stable
    /// frame-to-frame.
    pub(crate) fn macro_display_entries(&self) -> Vec<crate::macro_icons::MacroDisplayEntry> {
        use flexinput_core::macros as mac;
        fn scan(snarl: &Snarl<NodeData>, out: &mut Vec<crate::macro_icons::MacroDisplayEntry>) {
            use flexinput_core::menu as fm;
            for (_, node_ref) in snarl.nodes_ids_data() {
                let n = &node_ref.value;
                // A JSM Config's own macros — the ports its config names with
                // `@` — are targets like any Macro Output's.
                let owned = match n.module_id.as_str() {
                    "module.macro" => mac::ports_from_params(&n.params),
                    "module.jsm" => mac::ports_from_value(
                        n.params.get(flexinput_engine::eval::JSM_MACROS_PARAM),
                    ),
                    _ => Vec::new(),
                };
                {
                    for p in owned {
                        out.push(crate::macro_icons::MacroDisplayEntry {
                            pin: mac::macro_pin_id(&p.id),
                            name: p.name,
                            icon: p.icon,
                            icon_svg: p.icon_svg,
                            signal_type: p.signal_type,
                            tint: None,
                        });
                    }
                }
                // Virtual Menus are macro-style targets too: Show, Select,
                // Next and Previous entries per menu, wearing the menu's name +
                // icon (the chip painters badge each icon with its role).
                if n.module_id == "module.menu" {
                    if let Some(mid) = n.params.get("menu_id").and_then(|v| v.as_str()) {
                        let name = n.params.get("menu_name").and_then(|v| v.as_str()).unwrap_or("");
                        let name = if name.is_empty() { "Menu" } else { name };
                        let icon = n.params.get("menu_icon").and_then(|v| v.as_str()).unwrap_or("");
                        let icon_svg = n.params.get("menu_icon_svg").and_then(|v| v.as_str()).unwrap_or("");
                        for t in fm::TargetPin::ALL {
                            out.push(crate::macro_icons::MacroDisplayEntry {
                                pin: fm::target_pin(mid, t),
                                name: format!("{name} — {}", t.verb()),
                                icon: icon.to_string(),
                                icon_svg: icon_svg.to_string(),
                                signal_type: flexinput_core::SignalType::Bool,
                                tint: None,
                            });
                        }
                    }
                }
                if let Some(sp) = n.subpatch.as_ref() {
                    scan(&sp.snarl, out);
                }
            }
        }
        let mut v = Vec::new();
        scan(&self.tabs[self.active_tab].canvas.snarl, &mut v);
        v
    }

    /// Read a string-array draft as a Vec<String>.
    pub(crate) fn nav_remap_draft_vec(&self, outer: egui_snarl::NodeId, inner: egui_snarl::NodeId, key: &str)
        -> Vec<String>
    {
        let canvas = &self.tabs[self.active_tab].canvas;
        nav_scope(&canvas.snarl, outer)
            .and_then(|sp| sp.get_node(inner))
            .and_then(|node| node.params.get(key).and_then(|v| v.as_array()))
            .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default()
    }

    // ── KB/M picker addressing (arbitrary sub-patch depth) ────────────────
    // The Special picker can target a node sitting directly on the tab canvas
    // (`path = []`) or nested through any chain of sub-patches (`path` = the
    // subpatch node ids, outermost first). The old single-level `outer`
    // addressing silently wrote drafts into the wrong snarl for nodes more
    // than one level deep — the picker "picked" but the body never saw it.

    /// Resolve the picker's target node through its sub-patch path.
    pub(crate) fn picker_node(&self, path: &[usize], inner: egui_snarl::NodeId)
        -> Option<&crate::canvas::NodeData>
    {
        let mut snarl = &self.tabs[self.active_tab].canvas.snarl;
        for &p in path {
            snarl = &snarl.get_node(egui_snarl::NodeId(p))?.subpatch.as_ref()?.snarl;
        }
        snarl.get_node(inner)
    }

    /// Mutable resolve through the TAB canvas only. While a sub-patch editor
    /// window is open, the tab node's `sp` is a MIRROR — the editor's
    /// own `canvas` is the live copy, cloned over the mirror on every editor
    /// mutation (see `show_subpatch_editors`' write-back). Writing only here
    /// gets silently wiped by that clone, so picker writes must go through
    /// [`Self::picker_write`]; this is its building block.
    pub(crate) fn picker_tab_node_mut(&mut self, path: &[usize], inner: egui_snarl::NodeId)
        -> Option<&mut crate::canvas::NodeData>
    {
        let mut snarl = &mut self.tabs[self.active_tab].canvas.snarl;
        for &p in path {
            snarl = &mut snarl.get_node_mut(egui_snarl::NodeId(p))?.subpatch.as_mut()?.snarl;
        }
        snarl.get_node_mut(inner)
    }

    /// Open editor windows holding a live copy of the picker target: for each
    /// prefix of `path` whose sub-patch chain is open as an editor chain
    /// (top-level editor parented to the tab canvas, then children matched via
    /// `parent_editor_idx`), the deepest matching editor's canvas contains the
    /// target — reached by descending the REMAINING path elements as plain
    /// subpatch fields. Returns `(editor index, consumed prefix len)` pairs.
    pub(crate) fn picker_editor_hits(&self, path: &[usize]) -> Vec<(usize, usize)> {
        let mut hits = Vec::new();
        let mut parent: Option<usize> = None;
        for (k, &p) in path.iter().enumerate() {
            let Some(idx) = self.sub_patch_editors.iter().position(|e| {
                e.tab_idx == self.active_tab
                    && e.parent_editor_idx == parent
                    && e.node_id.0 == p
            }) else { break; };
            hits.push((idx, k + 1));
            parent = Some(idx);
        }
        hits
    }

    /// Apply `f` to EVERY live copy of the picker's target node: the tab
    /// canvas (mirror) plus each open sub-patch editor canvas along `path`.
    /// Keeping all copies identical means neither the editors' write-back
    /// (editor → parent, on editor mutation) nor their pre-sync (parent →
    /// editor, on parent mutation) can clobber a picked draft — the whole-
    /// snarl clone in either direction carries the same data.
    pub(crate) fn picker_write(&mut self, path: &[usize], inner: egui_snarl::NodeId,
        f: &dyn Fn(&mut crate::canvas::NodeData))
    {
        fn descend<'a>(
            mut snarl: &'a mut egui_snarl::Snarl<crate::canvas::NodeData>,
            path: &[usize],
        ) -> Option<&'a mut egui_snarl::Snarl<crate::canvas::NodeData>> {
            for &p in path {
                snarl = &mut snarl.get_node_mut(egui_snarl::NodeId(p))?
                    .subpatch.as_mut()?.snarl;
            }
            Some(snarl)
        }
        if let Some(node) = self.picker_tab_node_mut(path, inner) { f(node); }
        for (idx, consumed) in self.picker_editor_hits(path) {
            let root = &mut self.sub_patch_editors[idx].canvas.snarl;
            if let Some(node) = descend(root, &path[consumed..])
                .and_then(|s| s.get_node_mut(inner))
            { f(node); }
        }
    }

    /// Read a string-array param as a Vec from the picker's target node.
    pub(crate) fn picker_draft_vec(&self, path: &[usize], inner: egui_snarl::NodeId, key: &str) -> Vec<String> {
        self.picker_node(path, inner)
            .and_then(|node| node.params.get(key).and_then(|v| v.as_array()))
            .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default()
    }

    /// Write a string-array param on the picker's target node (all live copies).
    pub(crate) fn picker_set_draft(&mut self, path: &[usize], inner: egui_snarl::NodeId,
        key: &str, vals: &[String])
    {
        let arr: Vec<serde_json::Value> = vals.iter()
            .map(|s| serde_json::Value::String(s.clone())).collect();
        let val = serde_json::Value::Array(arr);
        let key = key.to_string();
        self.picker_write(path, inner, &move |node| {
            node.params.insert(key.clone(), val.clone());
        });
    }

    /// Read a string param from the picker's target node.
    pub(crate) fn picker_target_param_str(&self, path: &[usize], inner: egui_snarl::NodeId,
        key: &str) -> Option<String>
    {
        self.picker_node(path, inner)
            .and_then(|n| n.params.get(key).and_then(|v| v.as_str().map(String::from)))
    }

    /// Write a string param on the picker's target node (all live copies).
    pub(crate) fn picker_set_param_str(&mut self, path: &[usize], inner: egui_snarl::NodeId,
        key: &str, val: &str)
    {
        let key = key.to_string();
        let val = val.to_string();
        self.picker_write(path, inner, &move |node| {
            node.params.insert(key.clone(), serde_json::Value::String(val.clone()));
        });
    }

    // ── Where a session's lists live ──────────────────────────────────────
    // A Choose session fills drafts on its node — or, editing an existing
    // card, that card's own fields. The keys have the same shape either way
    // (`in` / `out` with `out_gap` / `out_dur` beside it, as a draft keeps
    // `<draft>_gap` / `<draft>_dur`), so only the container differs.

    /// What the open session keeps under `key`: a param of its node, or a
    /// field of the card it is editing.
    pub(crate) fn picker_slot_get(&self, key: &str) -> Option<serde_json::Value> {
        let inner = self.gamepad_nav.kbm_picker_node?;
        let node = self.picker_node(&self.gamepad_nav.kbm_picker_path, inner)?;
        match &self.gamepad_nav.kbm_picker_card {
            Some((cards_key, idx)) => node.params.get(cards_key)?.as_array()?.get(*idx)?.get(key).cloned(),
            None => node.params.get(key).cloned(),
        }
    }

    /// The pins of the session's list `key` (none for an empty key — a card
    /// with no output to choose).
    pub(crate) fn picker_slot_pins(&self, key: &str) -> Vec<String> {
        if key.is_empty() {
            return Vec::new();
        }
        // A list, or a single pin kept as a string (a Touch Zones draft's gesture).
        self.picker_slot_get(key)
            .and_then(|v| match v {
                serde_json::Value::String(s) if !s.is_empty() => Some(vec![s]),
                v => v.as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()),
            })
            .unwrap_or_default()
    }

    /// Set (`Some`) or remove (`None`) values where the session keeps them,
    /// on every live copy of its node.
    pub(crate) fn picker_slot_set(&mut self, entries: Vec<(String, Option<serde_json::Value>)>) {
        fn apply<M: FnMut(&str, Option<&serde_json::Value>)>(entries: &[(String, Option<serde_json::Value>)], mut put: M) {
            for (k, v) in entries {
                put(k, v.as_ref());
            }
        }
        let Some(inner) = self.gamepad_nav.kbm_picker_node else { return };
        let path = self.gamepad_nav.kbm_picker_path.clone();
        match self.gamepad_nav.kbm_picker_card.clone() {
            Some((cards_key, idx)) => {
                self.picker_write(&path, inner, &move |node| {
                    let Some(serde_json::Value::Array(cards)) = node.params.get_mut(&cards_key) else { return };
                    let Some(serde_json::Value::Object(card)) = cards.get_mut(idx) else { return };
                    apply(&entries, |k, v| match v {
                        Some(v) => { card.insert(k.to_string(), v.clone()); }
                        None => { card.remove(k); }
                    });
                });
                self.picker_card_remember();
            }
            None => self.picker_write(&path, inner, &move |node| {
                apply(&entries, |k, v| match v {
                    Some(v) => { node.params.insert(k.to_string(), v.clone()); }
                    None => { node.params.remove(k); }
                });
            }),
        }
    }

    /// Note the edited card's `in` / `out` as the session leaves them.
    fn picker_card_remember(&mut self) {
        self.gamepad_nav.kbm_picker_card_seen =
            Some((self.picker_slot_get("in"), self.picker_slot_get("out")));
    }

    /// End a card-edit session whose card changed under it — deleted, dragged
    /// elsewhere, replaced by a preset, undone — before it edits whichever
    /// card now sits at its index. Whatever changed the card owns that
    /// change's undo, so the session's baseline is dropped, not committed (an
    /// undo committed over would also wipe the redo stack). Called once a frame.
    pub(crate) fn keep_picker_card_edit_on_its_card(&mut self) {
        if !self.gamepad_nav.kbm_picker_open || self.gamepad_nav.kbm_picker_card.is_none() {
            return;
        }
        let now = (self.picker_slot_get("in"), self.picker_slot_get("out"));
        if self.gamepad_nav.kbm_picker_card_seen.as_ref() != Some(&now) {
            self.gamepad_nav.kbm_picker_card = None;
            self.gamepad_nav.kbm_picker_undo = None;
            self.close_kbm_picker();
        }
    }

    /// The card the open session is editing, published for its body to mark
    /// the row being changed. Called once a frame.
    pub(crate) fn publish_picker_card_edit(&self, ctx: &egui::Context) {
        let edit = match (&self.gamepad_nav.kbm_picker_card, self.gamepad_nav.kbm_picker_node) {
            (Some((cards_key, card)), Some(inner)) if self.gamepad_nav.kbm_picker_open => {
                Some(crate::canvas::viewer::PickerCardEdit {
                    path: self.gamepad_nav.kbm_picker_path.clone(),
                    inner: inner.0,
                    cards_key: cards_key.clone(),
                    card: *card,
                    stage: self.gamepad_nav.kbm_picker_stage,
                })
            }
            _ => None,
        };
        crate::canvas::viewer::set_picker_card_edit(ctx, edit);
    }

    /// End a card-edit session, if one is running: tidy the card the way Add
    /// leaves a new one (see `tidy_edited_card`), and commit the whole session
    /// as one undo entry. Called wherever the picker closes or another session
    /// replaces it.
    pub(crate) fn finish_picker_card_edit(&mut self) {
        let undo = self.gamepad_nav.kbm_picker_undo.take();
        self.gamepad_nav.kbm_picker_card_seen = None;
        let Some((cards_key, idx)) = self.gamepad_nav.kbm_picker_card.take() else { return };
        if let Some(inner) = self.gamepad_nav.kbm_picker_node {
            let path = self.gamepad_nav.kbm_picker_path.clone();
            // The input rules are for a device input's card; a lean's or a
            // zone's trigger is analog by nature.
            let input_rules = self.picker_node(&path, inner)
                .is_some_and(|n| matches!(n.module_id.as_str(), "module.remapper" | "module.map_action"));
            self.picker_write(&path, inner, &move |node| {
                let Some(serde_json::Value::Array(cards)) = node.params.get_mut(&cards_key) else { return };
                if let Some(serde_json::Value::Object(card)) = cards.get_mut(idx) {
                    crate::canvas::viewer::tidy_edited_card(card, input_rules);
                }
            });
        }
        // Only onto the tab it was taken from: a baseline from another tab
        // would swap that tab's whole patch in on undo.
        if let Some((tab, base)) = undo {
            if tab == self.active_tab {
                self.tabs[self.active_tab].canvas.commit_undo_if_changed(*base);
            }
        }
    }

    /// Open the shared Choose picker. `viewport` is the egui viewport the
    /// click came from (`None` = the main window) — the modal is drawn inside
    /// THAT viewport so it appears on the window the user is actually working in.
    ///
    /// A one-shot Learn the card had armed is dropped: choosing replaces it, and
    /// an armed capture holds gamepad nav, which the picker needs.
    ///
    /// A request naming a `card` edits that existing card in place; the whole
    /// session is one undo step (or part of the entered card's, when it was
    /// opened from inside one).
    pub(crate) fn open_special_picker(&mut self, req: crate::canvas::viewer::SpecialPickerRequest,
        viewport: Option<egui::ViewportId>)
    {
        // A card edit still open (another row clicked while the picker is up)
        // ends here, tidied and committed, before this session replaces it.
        self.finish_picker_card_edit();
        // A legacy Map Action card is a bare list of its inputs: make it the
        // object every other card is, so the session can address its `in`. (Ahead of the
        // undo snapshot: the same card in another form is no edit to undo.)
        if let Some((cards_key, idx)) = req.card.clone() {
            self.picker_write(&req.path, req.inner, &move |node| {
                let Some(serde_json::Value::Array(cards)) = node.params.get_mut(&cards_key) else { return };
                if let Some(slot) = cards.get_mut(idx) {
                    if let Some(pins) = slot.as_array().cloned() {
                        *slot = serde_json::json!({ "in": pins });
                    }
                }
            });
        }
        if req.card.is_some() {
            let covered = self.gamepad_nav.edit_level == crate::gamepad_nav::EditLevel::RemapCard
                && self.gamepad_nav.edit_baseline.is_some();
            self.gamepad_nav.kbm_picker_undo = (!covered).then(|| {
                (self.active_tab, Box::new(self.tabs[self.active_tab].canvas.snapshot_for_undo()))
            });
        }
        self.gamepad_nav.kbm_picker_card = req.card;
        if req.input_key.is_some() {
            self.picker_write(&req.path, req.inner, &|node| {
                node.params.insert("_nav_capture_armed".into(), serde_json::Value::Bool(false));
                node.params.insert("_nav_arm_idle".into(), serde_json::Value::Bool(false));
            });
        }
        self.gamepad_nav.kbm_picker_open = true;
        self.gamepad_nav.kbm_picker_idx = 0;
        self.gamepad_nav.kbm_picker_list = None;
        self.gamepad_nav.kbm_picker_node = Some(req.inner);
        self.gamepad_nav.kbm_picker_path = req.path;
        self.gamepad_nav.kbm_picker_draft_key = req.draft_key;
        self.gamepad_nav.kbm_picker_phase_key = req.phase_key;
        self.gamepad_nav.kbm_picker_touch_zones = req.touch_zones;
        self.gamepad_nav.kbm_picker_kbm_only = req.kbm_only;
        self.gamepad_nav.kbm_picker_exclude = req.exclude_pin_prefix;
        // Open where the side being chosen is: an input is on the pad, an
        // output most often a key.
        self.gamepad_nav.kbm_picker_tab = match req.stage {
            crate::kbm_picker::PickStage::Input => crate::kbm_picker::PickerTab::Gamepad,
            crate::kbm_picker::PickStage::Output => crate::kbm_picker::PickerTab::Kbm,
        };
        self.gamepad_nav.kbm_picker_stage = req.stage;
        self.gamepad_nav.kbm_picker_in_key = req.input_key;
        self.gamepad_nav.kbm_picker_inputs = req.inputs;
        self.gamepad_nav.kbm_picker_viewport = viewport;
        self.picker_select_tab(self.gamepad_nav.kbm_picker_tab);
        if self.gamepad_nav.kbm_picker_card.is_some() {
            self.picker_card_remember();
        }
    }

    /// The open session's tabs, in order. Typing text only ever wants keys;
    /// everything else has the Macros tab — empty or not, so it can be found.
    pub(crate) fn picker_tabs(&self) -> Vec<crate::kbm_picker::PickerTab> {
        use crate::kbm_picker::PickerTab;
        if self.gamepad_nav.kbm_picker_use == crate::gamepad_nav::PickerUse::Text || self.gamepad_nav.kbm_picker_kbm_only {
            return vec![PickerTab::Kbm];
        }
        // A zone's gestures sit on the gamepad's band, and are all there is.
        if self.picker_layout().gestures {
            return vec![PickerTab::Gamepad];
        }
        let mut tabs = vec![PickerTab::Kbm];
        if self.picker_layout().pad {
            tabs.push(PickerTab::Gamepad);
        }
        tabs.push(PickerTab::Macros);
        tabs.push(PickerTab::Layers);
        if self.picker_takes_midi() {
            tabs.push(PickerTab::Midi);
        }
        tabs
    }

    /// Whether the open session's mapping takes a MIDI message: a Remapper card on either
    /// side, a Lean section's or a Touch Zones / Virtual Menu / Area Mapper zone's output.
    /// (A Map Action and JSM's key names don't.)
    pub(crate) fn picker_takes_midi(&self) -> bool {
        if self.gamepad_nav.kbm_picker_use != crate::gamepad_nav::PickerUse::Chord || self.gamepad_nav.kbm_picker_kbm_only {
            return false;
        }
        let Some(inner) = self.gamepad_nav.kbm_picker_node else { return false };
        self.picker_node(&self.gamepad_nav.kbm_picker_path, inner)
            .is_some_and(|n| n.module_id != "module.map_action")
    }

    /// The MIDI message the picker's MIDI tab builds, as a pin for the side being chosen -
    /// or why it can't be added there.
    pub(crate) fn picker_midi_pin(&self, ctx: &egui::Context) -> Result<String, &'static str> {
        let Some(inner) = self.gamepad_nav.kbm_picker_node else { return Err("") };
        crate::kbm_picker::midi_tab_pin(
            crate::canvas::viewer::midi_pick_built(ctx, inner),
            self.gamepad_nav.kbm_picker_stage,
        )
    }

    /// The tab showing: the session's, or its first when it hasn't that one.
    pub(crate) fn picker_tab(&self) -> crate::kbm_picker::PickerTab {
        let tabs = self.picker_tabs();
        if tabs.contains(&self.gamepad_nav.kbm_picker_tab) {
            self.gamepad_nav.kbm_picker_tab
        } else {
            tabs[0]
        }
    }

    /// The cells on a tab of the open session's board. Shared by the renderer
    /// and the gamepad driver so what's drawn is what's navigable.
    pub(crate) fn picker_tab_cells(
        &self,
        tab: crate::kbm_picker::PickerTab,
        macros: &[crate::macro_icons::MacroDisplayEntry],
    ) -> Vec<crate::kbm_picker::PickerCell> {
        // The layers' pins ride with the macros (`macro_icons::layer_registry`).
        let mut all = macros.to_vec();
        all.extend(crate::macro_icons::layer_registry().iter().cloned());
        crate::kbm_picker::tab_cells(crate::kbm_picker::picker_cells(self.picker_layout(), &all), tab)
    }

    /// The draft param the picker is filling right now.
    pub(crate) fn picker_active_key(&self) -> String {
        match (self.gamepad_nav.kbm_picker_stage, &self.gamepad_nav.kbm_picker_in_key) {
            (crate::kbm_picker::PickStage::Input, Some(k)) => k.clone(),
            _ => self.gamepad_nav.kbm_picker_draft_key.clone(),
        }
    }

    /// Whether the session can switch sides: it has both an input and an
    /// output to fill.
    pub(crate) fn picker_has_both_stages(&self) -> bool {
        self.gamepad_nav.kbm_picker_in_key.is_some() && !self.gamepad_nav.kbm_picker_draft_key.is_empty()
    }

    /// Which clusters the board shows for the open session. Shared by the
    /// renderer and the gamepad driver so what's drawn is what's navigable.
    pub(crate) fn picker_layout(&self) -> crate::kbm_picker::PickerLayout {
        let chord = self.gamepad_nav.kbm_picker_use == crate::gamepad_nav::PickerUse::Chord;
        let tz = self.gamepad_nav.kbm_picker_touch_zones;
        crate::kbm_picker::PickerLayout {
            tz,
            // Every session has the pad: JSM names its buttons, and a mapping
            // card can send one as surely as Learn can capture one.
            pad: true,
            // A mapping card reads a stick's directions, and sends them as a
            // push (Remapper, Lean, Touch Zones alike).
            sticks: chord,
            // A whole stick: a Remapper's input or output, a Touch Zones zone's
            // output.
            whole_sticks: chord && (tz || self.gamepad_nav.kbm_picker_inputs),
            inputs: chord && self.gamepad_nav.kbm_picker_inputs,
            // Set Neutral Forward: any mapping card can send it.
            orient: chord,
            // A bound flick needs someone to turn it: an RWS Aim set to take them.
            flick: chord && self.flick_target_on_tab(),
            // The side being chosen is a Steam Controller: its two trackpads.
            steam: {
                let (input, output) = self.gamepad_nav.kbm_picker_skins.get();
                let side = match self.gamepad_nav.kbm_picker_stage {
                    crate::kbm_picker::PickStage::Input => input,
                    crate::kbm_picker::PickStage::Output => output,
                };
                side == crate::canvas::remapper_icons::Skin::Steam
            },
            // A Touch Zones zone's trigger: its gestures, on a board of their own.
            gestures: chord && tz && self.gamepad_nav.kbm_picker_in_key.is_some()
                && self.gamepad_nav.kbm_picker_stage == crate::kbm_picker::PickStage::Input,
        }
    }

    /// Is an RWS Aim anywhere on the active tab (nested sub-patches too) set as
    /// the target for the flicks cards send?
    pub(crate) fn flick_target_on_tab(&self) -> bool {
        fn scan(snarl: &Snarl<NodeData>) -> bool {
            snarl.nodes_ids_data().any(|(_, node_ref)| {
                let n = &node_ref.value;
                (n.module_id == "processing.rws"
                    && n.params.get(flexinput_core::flick::TARGET_PARAM)
                        .and_then(|v| v.as_bool()).unwrap_or(false))
                    || n.subpatch.as_ref().is_some_and(|sp| scan(&sp.snarl))
            })
        }
        scan(&self.tabs[self.active_tab].canvas.snarl)
    }

    /// Clear the chord the picker is filling. Clearing a Remapper or Map
    /// Action's INPUT puts it back to capturing, so a card can't be added with
    /// no input.
    pub(crate) fn picker_clear_draft(&mut self) {
        self.picker_set_chord(&crate::kbm_picker::TimedChord::default());
        self.gamepad_nav.kbm_picker_list = None;
    }

    /// Whether the side being chosen carries time (gaps, durations): an
    /// output does, an input doesn't.
    pub(crate) fn picker_side_timed(&self) -> bool {
        self.gamepad_nav.kbm_picker_stage == crate::kbm_picker::PickStage::Output
            && !self.gamepad_nav.kbm_picker_draft_key.is_empty()
    }

    /// The chord the picker is filling, with its timing.
    pub(crate) fn picker_chord(&self) -> crate::kbm_picker::TimedChord {
        let key = self.picker_active_key();
        let (gk, dk) = crate::kbm_picker::timing_keys(&key);
        crate::kbm_picker::TimedChord::from_params(
            self.picker_slot_pins(&key),
            self.picker_slot_get(&gk).as_ref(),
            self.picker_slot_get(&dk).as_ref(),
        )
    }

    /// Write the chord the picker is filling back, timing and all (on every
    /// live copy of the node). An input emptied puts a Remapper or Map Action
    /// back to capturing, so a card can't be added with no input.
    ///
    /// Editing an existing card writes the card's own list instead, keeps its
    /// timing only while there is some (as Add stores it) and moves no phase.
    pub(crate) fn picker_set_chord(&mut self, chord: &crate::kbm_picker::TimedChord) {
        let path = self.gamepad_nav.kbm_picker_path.clone();
        let Some(inner) = self.gamepad_nav.kbm_picker_node else { return; };
        // A zone's trigger is one gesture: the list's last, or none.
        if self.picker_layout().gestures {
            self.picker_set_gesture(chord.pins.last().map(String::as_str));
            return;
        }
        let key = self.picker_active_key();
        if self.gamepad_nav.kbm_picker_card.is_some() {
            let (gk, dk) = crate::kbm_picker::timing_keys(&key);
            let timed = chord.is_timed();
            self.picker_slot_set(vec![
                (key, Some(serde_json::json!(chord.pins))),
                (gk, timed.then(|| chord.gaps_json())),
                (dk, timed.then(|| chord.durs_json())),
            ]);
            return;
        }
        self.picker_set_draft(&path, inner, &key, &chord.pins);
        let (gk, dk) = crate::kbm_picker::timing_keys(&key);
        let (gaps, durs) = (chord.gaps_json(), chord.durs_json());
        self.picker_write(&path, inner, &move |node| {
            node.params.insert(gk.clone(), gaps.clone());
            node.params.insert(dk.clone(), durs.clone());
        });
        if self.gamepad_nav.kbm_picker_stage == crate::kbm_picker::PickStage::Input && chord.pins.is_empty() {
            self.picker_set_param_str(&path, inner, "ui_phase", "capturing");
        }
    }

    /// Set a Touch Zones zone's gesture, the trigger its Choose picks: a card's
    /// `in` becomes that one gesture (a card keeps the one it has rather than
    /// none); the draft's `_tz_trig` takes it and the zone moves on to its
    /// output, as a demonstrated gesture does, or with none goes back to choosing
    /// one — still a draft, so the picker stays up.
    pub(crate) fn picker_set_gesture(&mut self, pin: Option<&str>) {
        let path = self.gamepad_nav.kbm_picker_path.clone();
        let Some(inner) = self.gamepad_nav.kbm_picker_node else { return; };
        if self.gamepad_nav.kbm_picker_card.is_some() {
            if let Some(pin) = pin {
                self.picker_slot_set(vec![("in".to_string(), Some(serde_json::json!([pin])))]);
            }
            return;
        }
        let pin = pin.unwrap_or_default().to_string();
        self.picker_write(&path, inner, &move |node| {
            node.params.insert("_tz_trig".into(), serde_json::Value::from(pin.as_str()));
            let phase = if pin.is_empty() { crate::canvas::viewer::TZ_CHOOSING } else { "captured" };
            node.params.insert("_tz_phase".into(), serde_json::Value::from(phase));
        });
    }

    /// Apply an edit to the chord list, keeping the list's focus on something
    /// that still exists.
    pub(crate) fn picker_edit_chord(&mut self, edit: crate::kbm_picker::ChordEdit) {
        let timed = self.picker_side_timed();
        if !timed && !matches!(edit, crate::kbm_picker::ChordEdit::Delete(_)) {
            return;
        }
        let mut chord = self.picker_chord();
        chord.apply(edit);
        self.picker_set_chord(&chord);
        let n = chord.elems(timed).len();
        // The list's stops: its elements, and "+ Gap" after them when timed.
        let stops = n + usize::from(timed);
        self.gamepad_nav.kbm_picker_list = match (self.gamepad_nav.kbm_picker_list, edit) {
            // A new gap takes the focus.
            (_, crate::kbm_picker::ChordEdit::InsertGap(after)) => {
                let chord = self.picker_chord();
                let gap = match after {
                    Some(crate::kbm_picker::ChordElem::Item(i)) => crate::kbm_picker::ChordElem::Gap(i + 1),
                    Some(g) => g,
                    None => crate::kbm_picker::ChordElem::Gap(chord.pins.len()),
                };
                chord.elems(timed).iter().position(|e| *e == gap)
                    .or(self.gamepad_nav.kbm_picker_list)
            }
            (Some(_), _) if stops == 0 => None,
            (Some(f), _) => Some(f.min(stops - 1)),
            (None, _) => None,
        };
    }

    /// Whether the picker's current target accepts analog-only outputs (swipe).
    /// Lean sections are always analog (the lean gesture is the input); Remapper
    /// is analog only when its captured `draft_input` — or, editing a card,
    /// that card's `in` — holds an analog source.
    pub(crate) fn picker_analog_input_ok(&self) -> bool {
        let Some(inner) = self.gamepad_nav.kbm_picker_node else { return false; };
        if self.gamepad_nav.kbm_picker_touch_zones {
            // A Touch Zones / touchpad zone yields a continuous position, so
            // analog outputs (stick deflection, mouse-delta) apply. A Virtual
            // Menu zone instead triggers a DISCRETE selection, so analog outputs
            // make no sense — grey them out for menus only.
            let is_menu = self.picker_node(&self.gamepad_nav.kbm_picker_path.clone(), inner)
                .map(|n| n.module_id == "module.menu").unwrap_or(false);
            return !is_menu;
        }
        if self.gamepad_nav.kbm_picker_phase_key.is_some() {
            return true; // Lean: the gesture itself is analog.
        }
        let editing_card = self.gamepad_nav.kbm_picker_card.is_some();
        // A Lean card's trigger is the lean, analog by nature.
        if editing_card && self.picker_node(&self.gamepad_nav.kbm_picker_path, inner)
            .is_some_and(|n| n.module_id == "processing.gyro_3dof")
        {
            return true;
        }
        let in_key = if editing_card { "in" } else { "draft_input" };
        self.picker_slot_pins(in_key).iter()
            .any(|p| flexinput_engine::pin_allows_analog_mode(p))
    }

    /// Append one picked pin to the picker's draft chord (de-duped) and flip the
    /// target into the draft-visible phase. Shared by gamepad South and mouse
    /// click. Analog-only pins (swipe) are ignored unless the input is analog.
    pub(crate) fn picker_append_pin(&mut self, pin: &str) {
        let stage = self.gamepad_nav.kbm_picker_stage;
        if !crate::kbm_picker::stage_allows(stage, pin) { return; }
        let path = self.gamepad_nav.kbm_picker_path.clone();
        let Some(inner) = self.gamepad_nav.kbm_picker_node else { return; };
        // Editing an existing card: the pick joins that card's own list, the
        // same way it joins a draft — an input once, an output again only after
        // a gap — and nothing about the node's capture phase moves.
        let editing_card = self.gamepad_nav.kbm_picker_card.is_some();
        if stage == crate::kbm_picker::PickStage::Input && self.picker_layout().gestures {
            self.picker_set_gesture(Some(pin));
            // One gesture is the whole trigger: a new mapping goes on to what it
            // sends. (A card's gesture changed is all that edit was for.)
            if !editing_card && self.picker_has_both_stages() {
                self.picker_switch_stage(crate::kbm_picker::PickStage::Output);
            }
            return;
        }
        if stage == crate::kbm_picker::PickStage::Input {
            if editing_card {
                let mut ins = self.picker_slot_pins("in");
                if !ins.iter().any(|p| p == pin) {
                    ins.push(pin.to_string());
                    self.picker_slot_set(vec![("in".to_string(), Some(serde_json::json!(ins)))]);
                }
            } else if let Some(key) = self.gamepad_nav.kbm_picker_in_key.clone() {
                self.append_input_pin(&path, inner, &key, pin);
            }
            return;
        }
        // Gate analog-only outputs.
        let analog_only = matches!(pin,
            "touch_swipe_x" | "touch_swipe_y" | "scroll_x" | "scroll_y" | "left_stick" | "right_stick");
        if analog_only && !self.picker_analog_input_ok() { return; }
        if editing_card {
            let chord = self.picker_chord();
            if chord.takes(pin) {
                let mut out = chord.pins;
                out.push(pin.to_string());
                self.picker_slot_set(vec![("out".to_string(), Some(serde_json::json!(out)))]);
            }
            return;
        }
        let draft_key = self.gamepad_nav.kbm_picker_draft_key.clone();
        let phase_key = self.gamepad_nav.kbm_picker_phase_key.clone();
        self.append_output_pin(&path, inner, &draft_key, phase_key.as_deref(), pin);
    }

    /// Add one input pin to a Remapper / Map Action's input draft and latch it,
    /// as a finished Learn capture would: the Remapper moves on to its output
    /// (unless it is already learning one), the Map Action to Add.
    pub(crate) fn append_input_pin(
        &mut self,
        path: &[usize],
        inner: egui_snarl::NodeId,
        draft_key: &str,
        pin: &str,
    ) {
        let mut ins = self.picker_draft_vec(path, inner, draft_key);
        if !ins.iter().any(|p| p == pin) { ins.push(pin.to_string()); }
        self.picker_set_draft(path, inner, draft_key, &ins);
        let Some(node) = self.picker_node(path, inner) else { return; };
        let phase = node.params.get("ui_phase").and_then(|v| v.as_str()).unwrap_or("idle");
        let next = match node.module_id.as_str() {
            "module.remapper" if phase != "learning" => Some("ready_to_learn"),
            "module.map_action" => Some("ready_to_add"),
            _ => None,
        };
        if let Some(next) = next {
            self.picker_set_param_str(path, inner, "ui_phase", next);
        }
    }

    /// Add one output pin to a mapping module's output draft and move its phase
    /// on to "picked" — the one path the Special picker and the MIDI editor
    /// window both use, so a pick means the same whichever made it.
    pub(crate) fn append_output_pin(
        &mut self,
        path: &[usize],
        inner: egui_snarl::NodeId,
        draft_key: &str,
        phase_key: Option<&str>,
        pin: &str,
    ) {
        // A pin already picked is picked again only once a gap has passed
        // since it: "East, 50 ms, East" presses it twice.
        let (gk, dk) = crate::kbm_picker::timing_keys(draft_key);
        let chord = crate::kbm_picker::TimedChord::from_params(
            self.picker_draft_vec(path, inner, draft_key),
            self.picker_node(path, inner).and_then(|n| n.params.get(&gk)),
            self.picker_node(path, inner).and_then(|n| n.params.get(&dk)),
        );
        let mut out = chord.pins.clone();
        if chord.takes(pin) { out.push(pin.to_string()); }
        self.picker_set_draft(path, inner, draft_key, &out);
        // Swipe outputs require analog mode; the viewer's Add detects a swipe pin
        // in the draft and stamps `mode = "analog"` on the committed mapping.
        // The `ui_phase` flip only means something to the Remapper's own state
        // machine — a TZ/menu session (draft `_tz_draft_out`) must NOT get it.
        match phase_key {
            Some(pk) => self.picker_set_param_str(path, inner, pk, "ready"),
            None if draft_key == "draft_output" => {
                self.picker_set_param_str(path, inner, "ui_phase", "learning");
            }
            None => {}
        }
    }

    /// Ordered list of active action-button activation keys for the current
    /// phase. MUST match, in order and presence, the buttons the body renders
    /// (and the order it publishes their rects): Learn, Clear, Special, Add —
    /// each present only when the body shows it.
    pub(crate) fn nav_remap_action_items(&self, outer_id: egui_snarl::NodeId, inner: egui_snarl::NodeId)
        -> Vec<&'static str>
    {
        // Gyro Lean sections use a SEPARATE state model (`_lean_<side>_phase`
        // "idle"/"learning" + `_lean_<side>_draft`), and their body consumes
        // side-scoped `_nav_act_learn_<side>` / `_nav_act_add_<side>` flags.
        if let Some(side) = self.nav_lean_side(outer_id) {
            let phase = self.nav_lean_phase(outer_id, inner, side);
            let addable = matches!(phase.as_str(), "learning" | "ready");
            let draft = self.nav_lean_draft_len(outer_id, inner, side) > 0;
            // has_draft mirrors the body: any captured/picked output OR mid-learn.
            let has_draft = draft || matches!(phase.as_str(), "learning" | "ready");
            // Visual order (must match the body + published rects):
            // Learn (always), Choose (always), Clear(has_draft),
            // Add ((learning||ready) && draft non-empty). A MIDI message is
            // chosen in Choose's MIDI tab.
            let mut v = vec![if side == "left" { "_nav_act_learn_left" } else { "_nav_act_learn_right" }];
            v.push(if side == "left" { "_nav_act_special_left" } else { "_nav_act_special_right" });
            if has_draft {
                v.push(if side == "left" { "_nav_act_clear_left" } else { "_nav_act_clear_right" });
            }
            if addable && draft {
                v.push(if side == "left" { "_nav_act_add_left" } else { "_nav_act_add_right" });
            }
            return v;
        }

        let mid = self.nav_selected_module_id(outer_id);
        let phase = self.nav_remap_phase(outer_id, inner);
        let in_draft = self.nav_remap_draft_len(outer_id, inner, "draft_input") > 0;
        let out_draft = self.nav_remap_draft_len(outer_id, inner, "draft_output") > 0;
        let latched = matches!(phase.as_str(), "ready_to_learn" | "learning");
        let has_draft = in_draft || out_draft || latched;
        match mid.as_deref() {
            Some("module.remapper") => {
                // Visual order (must match the body + published rects): Learn,
                // Choose, Clear(has_draft), Add(in+out drafts && latched). A MIDI
                // message is chosen in Choose's MIDI tab.
                let mut v = vec!["_nav_act_learn", "_nav_act_special"];
                if has_draft { v.push("_nav_act_clear"); }
                if in_draft && out_draft && latched { v.push("_nav_act_add"); }
                v
            }
            // Map Action: Learn, Choose, Clear(has_draft), Add(in_draft).
            Some("module.map_action") => {
                let mut v = vec!["_nav_act_learn", "_nav_act_special"];
                if has_draft { v.push("_nav_act_clear"); }
                if in_draft { v.push("_nav_act_add"); }
                v
            }
            // Map Action / Combiner: Learn, Clear(has_draft), Add(in_draft).
            _ => {
                let mut v = vec!["_nav_act_learn"];
                if has_draft { v.push("_nav_act_clear"); }
                if in_draft { v.push("_nav_act_add"); }
                v
            }
        }
    }

    /// If the selected element is a gyro Lean section, return its side
    /// (`"left"`/`"right"`).
    pub(crate) fn nav_lean_side(&self, outer_id: egui_snarl::NodeId) -> Option<&'static str> {
        match self.nav_selected_element(outer_id).as_ref().map(|(_, e)| e.as_str()) {
            Some("lean_left") => Some("left"),
            Some("lean_right") => Some("right"),
            _ => None,
        }
    }

    /// Read a Lean section's phase param (`_lean_<side>_phase`, default "idle").
    pub(crate) fn nav_lean_phase(&self, outer: egui_snarl::NodeId, inner: egui_snarl::NodeId, side: &str) -> String {
        let key = if side == "left" { "_lean_left_phase" } else { "_lean_right_phase" };
        self.get_subpatch_param_str(outer, inner, key).unwrap_or_else(|| "idle".to_string())
    }

    /// Length of a Lean section's capture draft (`_lean_<side>_draft`).
    pub(crate) fn nav_lean_draft_len(&self, outer: egui_snarl::NodeId, inner: egui_snarl::NodeId, side: &str) -> usize {
        let key = if side == "left" { "_lean_left_draft" } else { "_lean_right_draft" };
        let canvas = &self.tabs[self.active_tab].canvas;
        nav_scope(&canvas.snarl, outer)
            .and_then(|sp| sp.get_node(inner))
            .and_then(|node| node.params.get(key).and_then(|v| v.as_array()))
            .map(|a| a.len()).unwrap_or(0)
    }

    /// Which sides of the selected card list's cards the picker can change:
    /// `(input, output)`. A Remapper card both, and a Touch Zones card its
    /// gesture and its outputs; a Map Action card its input (it has no output); a
    /// Lean card and a Virtual Menu or Area Mapper zone's card their outputs —
    /// their trigger is the lean or the zone.
    pub(crate) fn nav_card_picker_sides(&self, outer_id: egui_snarl::NodeId) -> (bool, bool) {
        if self.nav_lean_side(outer_id).is_some() {
            return (false, true);
        }
        match self.nav_selected_element(outer_id).as_ref().map(|(m, e)| (m.as_str(), e.as_str())) {
            Some(("module.remapper", _)) => (true, true),
            Some(("module.map_action", _)) => (true, false),
            Some(("module.touch_zones", "cards")) => (true, true),
            Some(("module.menu" | "module.area_mapper", "cards")) => (false, true),
            _ => (false, false),
        }
    }

    /// The side Select (input) or Start (output) asks the picker for this
    /// frame, in a card list being edited — only a side its cards have. These
    /// are the buttons it claims from the app-wide shortcuts
    /// (`nav_claimed_buttons`).
    pub(crate) fn nav_card_picker_press(
        &self,
        outer_id: egui_snarl::NodeId,
        nav: &crate::gamepad_nav::NavInput,
    ) -> Option<crate::kbm_picker::PickStage> {
        use crate::kbm_picker::PickStage;
        let (input, output) = self.nav_card_picker_sides(outer_id);
        if input && nav.is_rising("btn_back") {
            Some(PickStage::Input)
        } else if output && nav.is_rising("btn_start") {
            Some(PickStage::Output)
        } else {
            None
        }
    }

    /// A Virtual Menu's own targets, kept off its cards (`menu:<id>`).
    pub(crate) fn nav_menu_exclude(&self, outer_id: egui_snarl::NodeId, inner: egui_snarl::NodeId) -> Option<String> {
        (self.nav_selected_module_id(outer_id).as_deref() == Some("module.menu"))
            .then(|| self.get_subpatch_param_str(outer_id, inner, "menu_id"))
            .flatten()
            .map(|id| format!("menu:{id}"))
    }

    /// Open the Choose picker from the pad on the selected card list: on card
    /// `card`'s own side `stage` (editing it in place), or on the draft's when
    /// `None`. (A zone's draft is the TzCards driver's: whether its Choose is
    /// offered depends on the capture phase.) Over the game while the config
    /// overlay owns nav.
    pub(crate) fn nav_open_card_picker(
        &mut self,
        outer_id: egui_snarl::NodeId,
        inner: egui_snarl::NodeId,
        card: Option<usize>,
        stage: crate::kbm_picker::PickStage,
    ) {
        use crate::canvas::viewer::SpecialPickerRequest as Req;
        let path = nav_path(outer_id);
        let req = if let Some(side) = self.nav_lean_side(outer_id) {
            match card {
                Some(i) => Req::lean_card(inner, path, &format!("lean_{side}"), i),
                None => Req {
                    inner,
                    path,
                    draft_key: format!("_lean_{side}_draft"),
                    phase_key: Some(format!("_lean_{side}_phase")),
                    ..Default::default()
                },
            }
        } else {
            let module = self.nav_selected_element(outer_id).map(|(m, _)| m).unwrap_or_default();
            match (module.as_str(), card) {
                ("module.remapper", Some(i)) => Req::remapper_card(inner, path, i, stage),
                ("module.remapper", None) => Req {
                    stage,
                    ..Req::remapper(inner, path, &self.nav_remap_phase(outer_id, inner))
                },
                ("module.map_action", Some(i)) => Req::map_action_card(inner, path, i),
                ("module.map_action", None) => Req::map_action(inner, path),
                ("module.touch_zones" | "module.menu" | "module.area_mapper", Some(i)) => {
                    let gesture = module == "module.touch_zones";
                    Req::zone_card(inner, path, i, stage, gesture, self.nav_menu_exclude(outer_id, inner))
                }
                _ => return,
            }
        };
        let viewport = self.gamepad_nav.config_nav_sel.is_some()
            .then(crate::config_overlay::picker_viewport_id);
        self.open_special_picker(req, viewport);
    }

    /// Whether the card-list cursor (`RemapScroll`, `TzCards`) is on a card,
    /// not the action row — where Select / Start edit that card and a held
    /// South picks it up.
    pub(crate) fn nav_cards_on_card(&self) -> bool {
        use crate::gamepad_nav::EditLevel;
        let Some(outer) = self.nav_driving_outer_id() else { return false };
        let Some(inner) = self.nav_selected_inner_node(outer) else { return false };
        let at = self.gamepad_nav.card_index;
        match self.gamepad_nav.edit_level {
            EditLevel::RemapScroll => {
                self.nav_remap_card_count(outer) > 0 && at >= self.nav_remap_action_items(outer, inner).len()
            }
            EditLevel::TzCards => {
                !self.nav_tz_zone_card_indices(outer, inner).is_empty()
                    && at >= self.nav_tz_actions(outer, inner).len()
            }
            _ => false,
        }
    }

    /// What Select and Start do in the selected card list right now, for the
    /// legend: each names what it opens — the focused card's side ("Edit …") or
    /// the draft's ("Choose …") — or is `None` where it does nothing.
    pub(crate) fn nav_card_picker_hints(&self) -> (Option<&'static str>, Option<&'static str>) {
        use crate::gamepad_nav::EditLevel;
        let Some(outer) = self.nav_driving_outer_id() else { return (None, None) };
        let (input, output) = self.nav_card_picker_sides(outer);
        let level = self.gamepad_nav.edit_level;
        let on_card = match level {
            EditLevel::RemapCard => true,
            EditLevel::RemapScroll | EditLevel::TzCards => self.nav_cards_on_card(),
            _ => return (None, None),
        };
        // A zone's draft has a Choose only in the phases that offer one.
        let draft_output = level != EditLevel::TzCards || self.nav_selected_inner_node(outer)
            .is_some_and(|inner| self.nav_tz_actions(outer, inner).contains(&"assign"));
        (
            input.then_some(if on_card { "Edit input" } else { "Choose input" }),
            (output && (on_card || draft_output)).then_some(if on_card { "Edit output" } else { "Choose output" }),
        )
    }

    /// Enter card `card_idx` to edit its fields (`RemapCard`), returning to
    /// `back` on exit, snapshotting for one undo entry on the way out.
    pub(crate) fn nav_remap_enter_card(&mut self, card_idx: usize, back: crate::gamepad_nav::EditLevel) {
        self.gamepad_nav.edit_level = crate::gamepad_nav::EditLevel::RemapCard;
        self.gamepad_nav.card_return_level = back;
        self.gamepad_nav.remap_card = card_idx;
        self.gamepad_nav.card_field = 0;
        self.gamepad_nav.edit_baseline = Some(Box::new(
            self.tabs[self.active_tab].canvas.snapshot_for_undo()));
    }

    /// Whether the selected widget's cards can be reordered now: not while its
    /// filter narrows the list, the rule the mouse's drag follows too. A zone's
    /// list has no filter (the zone is its tab).
    pub(crate) fn nav_remap_can_move(&self, ctx: &egui::Context, outer_id: egui_snarl::NodeId) -> bool {
        if self.nav_remap_mappings_key(outer_id) == "zone_maps" {
            return true;
        }
        let (Some(inner), Some((module_id, _))) =
            (self.nav_selected_inner_node(outer_id), self.nav_selected_element(outer_id))
        else {
            return false;
        };
        let id = crate::canvas::viewer::mapping_filter_id(&module_id, inner.0, self.nav_lean_side(outer_id));
        !crate::canvas::viewer::mapping_filter_narrows(ctx, id)
    }

    /// Pick card `card_idx` up to move it (`RemapMove`), returning to `back`
    /// (`RemapScroll` / `TzCards`) when it's put down. The move is one undo
    /// step, from here to where it's put down.
    pub(crate) fn nav_remap_pick_up(&mut self, card_idx: usize, back: crate::gamepad_nav::EditLevel) {
        // A move left open (nav taken elsewhere mid-move) is closed first.
        self.nav_remap_commit_move();
        self.gamepad_nav.edit_level = crate::gamepad_nav::EditLevel::RemapMove;
        self.gamepad_nav.card_return_level = back;
        self.gamepad_nav.remap_card = card_idx;
        self.gamepad_nav.card_move_baseline =
            Some((self.active_tab, Box::new(self.tabs[self.active_tab].canvas.snapshot_for_undo())));
    }

    /// Commit a card move as one undo entry — only onto the tab it began on.
    fn nav_remap_commit_move(&mut self) {
        if let Some((tab, base)) = self.gamepad_nav.card_move_baseline.take() {
            if tab == self.active_tab {
                self.tabs[self.active_tab].canvas.commit_undo_if_changed(*base);
            }
        }
    }

    /// Drive a picked-up card (`RemapMove`): up / down move it one place
    /// through the list (held, they repeat) — a zone's card among its own
    /// zone's, the list it's shown in — South puts it down and enters it, East
    /// puts it down. Nothing else acts while it's held up.
    pub(crate) fn nav_drive_remap_move(
        &mut self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
        nav: &crate::gamepad_nav::NavInput,
        step_dir: Option<crate::gamepad_nav::NavDir>,
    ) {
        use crate::gamepad_nav::{EditLevel, NavDir};
        let back = self.gamepad_nav.card_return_level;
        let Some(inner) = self.nav_selected_inner_node(outer_id) else {
            self.nav_remap_commit_move();
            self.gamepad_nav.edit_level = EditLevel::Widget;
            return;
        };
        let count = self.nav_remap_card_count(outer_id);
        if count == 0 {
            self.nav_remap_commit_move();
            self.gamepad_nav.edit_level = back;
            return;
        }
        if self.gamepad_nav.remap_card >= count {
            self.gamepad_nav.remap_card = count - 1;
        }
        let idx = self.gamepad_nav.remap_card;
        let zone_list = self.nav_remap_mappings_key(outer_id) == "zone_maps";
        let put_down = nav.is_rising("btn_east") || nav.is_rising("btn_south");
        if put_down {
            self.nav_remap_commit_move();
            // The list's cursor lands on the card where it now is.
            self.gamepad_nav.card_index = if back == EditLevel::TzCards {
                let shown = self.nav_tz_zone_card_indices(outer_id, inner);
                self.nav_tz_actions(outer_id, inner).len() + shown.iter().position(|&c| c == idx).unwrap_or(0)
            } else {
                self.nav_remap_action_items(outer_id, inner).len() + idx
            };
            if nav.is_rising("btn_south") {
                self.nav_remap_enter_card(idx, back);
            } else {
                self.gamepad_nav.edit_level = back;
            }
        } else {
            let dir = match step_dir {
                Some(NavDir::Up) => -1,
                Some(NavDir::Down) => 1,
                _ => 0,
            };
            if dir != 0 {
                let mut landed = None;
                self.nav_remap_with_mappings(outer_id, |arr| {
                    landed = if zone_list {
                        crate::canvas::viewer::step_card_in_group(arr, idx, dir, crate::canvas::viewer::same_zone)
                    } else {
                        crate::canvas::viewer::step_card(arr, idx, dir)
                    };
                    landed.is_some()
                });
                if let Some(to) = landed {
                    self.gamepad_nav.remap_card = to;
                }
            }
        }
        self.nav_publish_remap_selection(ctx, outer_id, inner);
    }

    /// Publish the RemapScroll selection (action vs card) so the body glows the
    /// focused item. Action items glow their button rect (published by the body);
    /// cards glow via the existing card-rect publish.
    pub(crate) fn nav_publish_remap_selection(&self, ctx: &egui::Context,
        outer_id: egui_snarl::NodeId, inner: egui_snarl::NodeId)
    {
        let n_actions = self.nav_remap_action_items(outer_id, inner).len();
        let sel = self.gamepad_nav.card_index;
        let pass = ctx.cumulative_pass_nr();
        let scope = self.nav_remap_mappings_key(outer_id);
        // A picked-up card glows as an entered one does, and says it's moving.
        let moving = self.gamepad_nav.edit_level == crate::gamepad_nav::EditLevel::RemapMove;
        let entered = moving || matches!(self.gamepad_nav.edit_level,
            crate::gamepad_nav::EditLevel::RemapCard);
        // (selected_action_index or usize::MAX, card_index or usize::MAX, entered)
        let (act_sel, card_sel) = if entered {
            (usize::MAX, self.gamepad_nav.remap_card)
        } else if sel < n_actions {
            (sel, usize::MAX)
        } else {
            (usize::MAX, sel - n_actions)
        };
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::new(("gp_nav_remap_card", inner.0, scope)),
                (pass, card_sel, entered));
            d.insert_temp(egui::Id::new(("gp_nav_remap_action", inner.0, scope)),
                (pass, act_sel));
            d.insert_temp(egui::Id::new(("gp_nav_remap_card_moving", inner.0, scope)),
                (pass, if moving { card_sel } else { usize::MAX }));
        });
        ctx.request_repaint();
    }

    /// Read the remapper-family node's `ui_phase` (default "capturing").
    pub(crate) fn nav_remap_phase(&self, outer_id: egui_snarl::NodeId, inner: egui_snarl::NodeId) -> String {
        self.get_subpatch_param_str(outer_id, inner, "ui_phase")
            .unwrap_or_else(|| "capturing".to_string())
    }
    /// Length of the captured input/output drafts.
    pub(crate) fn nav_remap_draft_len(&self, outer_id: egui_snarl::NodeId, inner: egui_snarl::NodeId, key: &str) -> usize {
        let canvas = &self.tabs[self.active_tab].canvas;
        nav_scope(&canvas.snarl, outer_id)
            .and_then(|sp| sp.get_node(inner))
            .and_then(|node| node.params.get(key).and_then(|v| v.as_array()))
            .map(|a| a.len()).unwrap_or(0)
    }


    /// Drive header-field editing of the entered mapping card (`RemapCard`):
    /// left/right move between the fields that APPLY for the current mode
    /// (press-mode / time-gap / hold / turbo — grayed-out ones skipped), up/down
    /// or South edit the focused field, North resets the card, East exits.
    /// A Remapper card whose "in order" toggle applies reaches it next, as field
    /// 8 (the in pill). Analog cards extend past the header onto the response-
    /// curve section: field 4 = show/hide graph, 5 = enter dot editing (when
    /// open), 6 = threshold toggle (when open + applicable).
    pub(crate) fn nav_drive_remap_card(
        &mut self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
        nav: &crate::gamepad_nav::NavInput,
        dt: f32,
        step_dir: Option<crate::gamepad_nav::NavDir>,
        rt_rising: bool,
        mag: f32,
    ) {
        use crate::gamepad_nav::{EditLevel, NavDir};
        // Where to pop back to on exit — RemapScroll for the Remapper, TzCards for
        // Touch Zones (set at entry). Lets this driver be shared by both.
        let ret = self.gamepad_nav.card_return_level;
        if nav.is_rising("btn_east") {
            self.gamepad_nav.edit_level = ret;
            if let Some(baseline) = self.gamepad_nav.edit_baseline.take() {
                self.tabs[self.active_tab].canvas.commit_undo_if_changed(*baseline);
            }
            return;
        }
        let Some(inner) = self.nav_selected_inner_node(outer_id) else {
            self.gamepad_nav.edit_level = ret;
            return;
        };
        let _ = inner;
        // Clamp the entered-card index to the live card range so a stale index
        // (count shrank, e.g. a card was deleted) edits a valid card instead of
        // silently bailing to RemapScroll (the "modes/toggles don't work" bug).
        let count = self.nav_remap_card_count(outer_id);
        if count == 0 {
            self.gamepad_nav.edit_level = ret;
            return;
        }
        if self.gamepad_nav.remap_card >= count {
            self.gamepad_nav.remap_card = count - 1;
        }
        let idx = self.gamepad_nav.remap_card;
        // Select / Start: the picker on this card's input / output, where it
        // has that side (a zone's or a Lean card's output only, a Map Action's
        // input only). Back from it, the card is still entered, the field
        // where it was.
        if let Some(stage) = self.nav_card_picker_press(outer_id, nav) {
            self.nav_open_card_picker(outer_id, inner, Some(idx), stage);
            ctx.request_repaint();
            return;
        }
        // North resets the entered card's press mode + params to default.
        if nav.is_rising("btn_north") {
            self.nav_remap_reset_card(outer_id, idx);
        }
        // Header fields, in display order: 0=press-mode, 1=time-gap, 2=hold,
        // 3=turbo. Which apply comes from the card's own rule
        // (`CardOptions`), so the inert ones are skipped.
        if self.nav_remap_card_mode(outer_id, idx).is_none() {
            self.gamepad_nav.edit_level = ret;
            return;
        };
        let order_applies = self.nav_selected_is_remapper(outer_id)
            && self.nav_remap_card_json(outer_id, idx)
                .is_some_and(|m| flexinput_engine::in_order_applies(&m));
        // The card's own rule for which options do anything (greyed there).
        let opts = self.nav_remap_card_json(outer_id, idx)
            .map(|m| crate::canvas::viewer::CardOptions::of(&m, self.nav_selected_is_remapper(outer_id)));
        let (gap_applies, hold_applies, turbo_applies) = opts
            .map_or((false, false, false), |o| (o.gap_applies, o.hold_applies, o.turbo_applies));
        // Field 0 (press-mode) always applies.
        let applies = [true, gap_applies, hold_applies, turbo_applies];

        // Response-curve section fields extend past the header for analog cards
        // (and, for Touch Zones, swipe-direction cards): 4 = show/hide graph, 5 =
        // enter dot editing (only when shown), 6 = threshold toggle (only when
        // shown + applicable). Touch Zones cards reach their curve/threshold the
        // SAME way as the Remapper — this shared driver, not a separate flow.
        let scope = self.nav_remap_mappings_key(outer_id);
        let is_tz = matches!(ret, EditLevel::TzCards);
        let curve_shape = self.nav_card_curve_shape(outer_id, idx);
        let curve_open = curve_shape.is_some()
            && self.nav_card_curve_open(ctx, inner, scope, idx);
        // Ordered list of reachable field ids for this card.
        let mut nav_fields: Vec<usize> = (0..4).filter(|&f| applies[f]).collect();
        // Field 8 (Remapper): the "in order" toggle on the in pill — the next stop
        // right of the header, ahead of the response-curve section below it.
        if order_applies {
            nav_fields.push(8);
        }
        // MIDI chips, in the order they sit: the in row's, then the out row's —
        // field 100 + i is in-chip i, 200 + i out-chip i. South opens the MIDI
        // editor on that chip. A chip with nothing to tune (transport, SysEx) is
        // skipped, as the card skips offering it. Every card shape but Lean's: a
        // Lean card draws its OUTPUTS in the row the renderer publishes as the in
        // row, so its field ids wouldn't line up — its chips stay mouse-only.
        let mut midi_chip_fields: Vec<(usize, bool, usize)> = Vec::new();
        if self.nav_lean_side(outer_id).is_none() {
            if let Some(card) = self.nav_remap_card_json(outer_id, idx) {
                for (side_out, key, base) in [(false, "in", 100usize), (true, "out", 200usize)] {
                    let pins = card.get(key).and_then(|v| v.as_array()).cloned().unwrap_or_default();
                    for (i, p) in pins.iter().enumerate() {
                        let Some(p) = p.as_str() else { continue };
                        if !crate::canvas::viewer::midi_chip_rows(p, side_out).is_empty() {
                            nav_fields.push(base + i);
                            midi_chip_fields.push((base + i, side_out, i));
                        }
                    }
                }
            }
        }
        if let Some(show_threshold) = curve_shape {
            nav_fields.push(4);
            if curve_open {
                nav_fields.push(5);
                if show_threshold { nav_fields.push(6); }
            }
        }
        // Fields 10–12 + 13: an IMU card's range per family it reads, then its
        // Log/Exp — the value boxes under the curve, so reached once it's open.
        if curve_open {
            let kinds = self.nav_remap_card_json(outer_id, idx)
                .map(|m| flexinput_core::imu::kinds_read(
                    m.get("in").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str())))
                .unwrap_or_default();
            if !kinds.is_empty() {
                nav_fields.extend(kinds.iter().map(|&k| crate::canvas::viewer::imu_range_field(k) as usize));
                nav_fields.push(crate::canvas::viewer::IMU_LOG_FIELD as usize);
            }
        }
        // Fields 14–17: an analog press card's ticks, the row under the curve — their
        // strength, and while on their steps, softness and strength curve.
        if curve_open && self.nav_card_press(outer_id, idx).is_some_and(|p| p.analog) {
            let [strength, steps, soft, curve] = crate::canvas::viewer::PRESS_TICK_FIELDS.map(|f| f as usize);
            nav_fields.push(strength);
            let on = self.nav_remap_card_json(outer_id, idx)
                .and_then(|m| m.get(flexinput_engine::eval::PRESS_TICK_KEY).and_then(|v| v.as_f64()))
                .is_some_and(|v| v > 0.0);
            if on {
                nav_fields.extend([steps, soft, curve]);
            }
        }
        // Field 7 (Touch Zones only): the per-card "Rel. center" (adaptive) slider,
        // shown for the same cards the body reveals it on — so it's finally gamepad-
        // reachable, changed with up/down like any other field.
        if is_tz && self.nav_tz_card_shows_adaptive(outer_id, inner, idx) {
            nav_fields.push(7);
        }
        // Field 9 (Area Mapper only): the card's trigger — In / Enter / Leave —
        // on the "Fires" row under it.
        if is_tz && self.nav_is_area(outer_id) {
            nav_fields.push(9);
        }

        // Left/right move within the reachable field list (wrapping).
        let move_dir = match step_dir {
            Some(NavDir::Left) => -1i32,
            Some(NavDir::Right) => 1,
            _ => 0,
        };
        let want = self.gamepad_nav.card_field;
        // Current position in the list; if the focused field is no longer
        // reachable (mode changed / section collapsed), snap to the nearest one.
        let cur_pos = nav_fields.iter().position(|&f| f == want)
            .unwrap_or_else(|| nav_fields.iter().filter(|&&f| f < want).count()
                .min(nav_fields.len().saturating_sub(1)));
        let pos = if move_dir != 0 && !nav_fields.is_empty() {
            ((cur_pos as i32 + move_dir).rem_euclid(nav_fields.len() as i32)) as usize
        } else {
            cur_pos
        };
        let field = nav_fields.get(pos).copied().unwrap_or(0);
        self.gamepad_nav.card_field = field;

        // Edit the focused field with up/down (and South for toggles / mode).
        let edit_press = match step_dir {
            Some(NavDir::Up) => 1i32,
            Some(NavDir::Down) => -1,
            _ => 0,
        };
        let south = nav.is_rising("btn_south") || rt_rising;
        match field {
            0 => {
                // Press mode: South OPENS the press-mode picker (a modal list of
                // the available modes with glyphs + labels) so the user can see
                // what each option does. Up/down still nudge the mode inline as a
                // quick alternative.
                if south {
                    let cur = self.nav_remap_card_mode(outer_id, idx)
                        .unwrap_or_else(|| "down".to_string());
                    self.gamepad_nav.press_mode_open = true;
                    self.gamepad_nav.press_mode_card = idx;
                    self.gamepad_nav.press_mode_outer = Some(outer_id);
                    self.gamepad_nav.press_mode_idx =
                        self.nav_press_modes(outer_id, idx).iter().position(|m| *m == cur).unwrap_or(0);
                } else if edit_press != 0 {
                    self.nav_remap_cycle_mode(outer_id, idx, edit_press);
                }
            }
            1 => {
                // Time gap (window_ms): decade-ish nudge, 10..5000.
                let mut delta = 0.0f32;
                let fine = self.gamepad_nav.fine_increment;
                if nav.is_rising("btn_west") {
                    self.gamepad_nav.fine_increment = !self.gamepad_nav.fine_increment;
                }
                let step = if fine { 1.0 } else { 5.0 };
                // Discrete dpad step OR continuous stick — not both, so the two
                // don't double-count / fight. Up = increase for both. In this
                // codebase up-stick is +y (see gamepad_nav::stick_dir), so use
                // +lstick.y directly (the prior `-y` inverted the stick relative
                // to the dpad).
                if mag > 0.5 {
                    let accel = self.settings.cursor_accel.max(1.0);
                    let c = nav.lstick.y;
                    delta += c.signum() * c.abs().powf(accel) * step * 40.0 * dt;
                } else if edit_press != 0 {
                    delta += edit_press as f32 * step;
                }
                if delta != 0.0 {
                    self.nav_remap_nudge_window(outer_id, idx, delta);
                }
            }
            2 => {
                if south || edit_press != 0 {
                    let cur = self.nav_remap_card_bool(outer_id, idx, "sustain");
                    let next = if south { !cur } else { edit_press > 0 };
                    self.nav_remap_set_card_bool(outer_id, idx, "sustain", next);
                }
            }
            3 => {
                if south || edit_press != 0 {
                    let cur = self.nav_remap_card_bool(outer_id, idx, "turbo");
                    let next = if south { !cur } else { edit_press > 0 };
                    self.nav_remap_set_card_bool(outer_id, idx, "turbo", next);
                }
            }
            4 => {
                // Show/hide the response-curve graph.
                if south || edit_press != 0 {
                    let now = self.nav_card_curve_open(ctx, inner, scope, idx);
                    let next = if south { !now } else { edit_press > 0 };
                    self.nav_set_card_curve_open(ctx, inner, scope, idx, next);
                }
            }
            5 => {
                // Focused on the graph: publish the curve-focus flag so the body
                // rings the graph (and keeps the section open); South enters the
                // shared dot editor (returns here on exit).
                let fpass = ctx.cumulative_pass_nr();
                ctx.data_mut(|d| d.insert_temp(
                    egui::Id::new(("gp_nav_tz_curve_focus", inner.0)), fpass));
                if south {
                    self.gamepad_nav.edit_level = EditLevel::CurveDots;
                    self.gamepad_nav.curve_return_level = EditLevel::RemapCard;
                    self.gamepad_nav.curve_dot = 0;
                    self.gamepad_nav.curve_sustain_focus = false;
                    if self.gamepad_nav.edit_baseline.is_none() {
                        self.gamepad_nav.edit_baseline = Some(Box::new(
                            self.tabs[self.active_tab].canvas.snapshot_for_undo()));
                    }
                }
            }
            6 => {
                // South toggles the activation threshold on/off; up/down + stick-Y
                // nudge its value (only while present), so it's fully gamepad-editable.
                if south {
                    let base = self.tabs[self.active_tab].canvas.snapshot_for_undo();
                    if self.nav_toggle_card_threshold(outer_id, idx) {
                        self.tabs[self.active_tab].canvas.commit_undo_if_changed(base);
                    }
                } else {
                    let mut delta = 0.0f32;
                    if mag > 0.5 {
                        let accel = self.settings.cursor_accel.max(1.0);
                        let c = nav.lstick.y;
                        delta += c.signum() * c.abs().powf(accel) * 0.6 * dt;
                    } else if edit_press != 0 {
                        delta += edit_press as f32 * 0.02;
                    }
                    if delta != 0.0 {
                        self.nav_nudge_card_threshold(outer_id, idx, delta);
                    }
                }
            }
            10..=13 => {
                // An IMU card's range (10–12, by ratio) or Log/Exp (13, by
                // amount): up/down step, the stick sweeps.
                let kind = flexinput_core::imu::ImuKind::ALL.get(field - 10).copied();
                let c = if mag > 0.5 {
                    let accel = self.settings.cursor_accel.max(1.0);
                    nav.lstick.y.signum() * nav.lstick.y.abs().powf(accel) * dt
                } else {
                    0.0
                };
                let by = match kind {
                    Some(_) if edit_press != 0 => 1.1f32.powi(edit_press),
                    Some(_) => (c * 1.5).exp(),
                    None if edit_press != 0 => edit_press as f32 * 0.05,
                    None => c * 0.6,
                };
                let idle = if kind.is_some() { by == 1.0 } else { by == 0.0 };
                if !idle {
                    self.nav_nudge_card_imu(outer_id, idx, kind, by);
                }
            }
            8 => {
                // "In order" toggle: South flips it, up/down set it on/off.
                if south || edit_press != 0 {
                    let cur = self.nav_remap_card_bool(outer_id, idx, "in_order");
                    let next = if south { !cur } else { edit_press > 0 };
                    if next != cur {
                        self.nav_remap_card_obj_mut(outer_id, idx, |m| {
                            if next {
                                m.insert("in_order".into(), serde_json::Value::Bool(true));
                            } else {
                                m.remove("in_order");
                            }
                            true
                        });
                    }
                }
            }
            f if f >= 100 => {
                // A MIDI chip: South opens the MIDI editor on it.
                if south {
                    if let Some(&(_, side_out, pin_idx)) = midi_chip_fields.iter().find(|(id, _, _)| *id == f) {
                        self.open_midi_modal(crate::canvas::viewer::MidiModalRequest {
                            inner,
                            path: nav_path(outer_id),
                            purpose: crate::canvas::viewer::MidiModalPurpose::Chip {
                                card: idx,
                                cards_key: scope.to_string(),
                                side_out,
                                pin_idx,
                            },
                        }, None);
                    }
                }
            }
            9 => {
                // Area Mapper trigger: South steps it on, up/down step either way.
                let dir = if south { 1 } else { edit_press };
                if dir != 0 {
                    const TRIGS: [&str; 3] = ["area_in", "area_enter", "area_leave"];
                    self.nav_remap_card_obj_mut(outer_id, idx, |m| {
                        let cur = m.get("in").and_then(|v| v.as_array())
                            .and_then(|a| a.first()).and_then(|v| v.as_str()).unwrap_or("area_in");
                        let at = TRIGS.iter().position(|t| *t == cur).unwrap_or(0) as i32;
                        let next = TRIGS[(at + dir).rem_euclid(3) as usize];
                        m.insert("in".into(), serde_json::json!([next]));
                        true
                    });
                }
            }
            14..=17 => {
                // An analog press card's ticks: up/down step the values, South (and
                // up/down) the strength curve.
                let dir = if south && field == 17 { 0 } else { edit_press };
                if dir != 0 || (south && field == 17) {
                    self.nav_step_card_press_tick(outer_id, idx, field as u64, dir);
                }
            }
            7 => {
                // Touch Zones "Rel. center" (adaptive): up/down + stick-Y nudge 0..1.
                let mut delta = 0.0f32;
                if mag > 0.5 {
                    let accel = self.settings.cursor_accel.max(1.0);
                    let c = nav.lstick.y;
                    delta += c.signum() * c.abs().powf(accel) * 0.6 * dt;
                } else if edit_press != 0 {
                    delta += edit_press as f32 * 0.05;
                }
                if delta != 0.0 {
                    self.nav_tz_nudge_adaptive(outer_id, idx, delta);
                }
            }
            _ => {}
        }

        // Publish selected card + focused field so the body glows them.
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::new(("gp_nav_remap_card", inner.0, scope)), (pass, idx, true));
            d.insert_temp(egui::Id::new(("gp_nav_remap_card_field", inner.0, scope)), (pass, field as u64));
        });
        ctx.request_repaint();
    }
}

// ── Mapping-preview chip jump: a fading ring on the landed mapping ──────────

/// A mapping-preview chip jump's fading ring: the host canvas (a tab canvas
/// keyed by its view salt, an Easy body keyed by ("easy", node)), the module
/// whose body shows the card, the card list, the card id, the layout item
/// index for a fallback ring, and when the jump landed. The ring fades away
/// within 5 seconds.
#[derive(Clone)]
pub(crate) struct JumpGlow {
    pub host: u64,
    pub inner: usize,
    pub scope: &'static str,
    pub cid: Option<String>,
    /// Ring the card's response-curve section (the curve channel) rather than
    /// the card itself - a curve click on a card.
    pub curve: bool,
    pub item: usize,
    pub start: std::time::Instant,
}

pub(crate) fn jump_glow_id() -> egui::Id {
    egui::Id::new("fxi_jump_glow")
}

/// The host a jump ring aimed at the Easy I/O panel's device card rings on:
/// the digital-triggers bridge is a source-level setting, and that row is
/// where the Easy mode shows it.
pub(crate) fn io_jump_host() -> u64 {
    egui::Id::new("fxi_jump_io").value()
}

/// `remove_temp` wants a `Default`; a fresh glow is the harmless one (the
/// consumers gate on the age, which is zero for an instant-old start).
impl Default for JumpGlow {
    fn default() -> Self {
        Self {
            host: 0,
            inner: 0,
            scope: "",
            cid: None,
            curve: false,
            item: usize::MAX,
            start: std::time::Instant::now(),
        }
    }
}

pub(crate) fn request_jump_glow(ctx: &egui::Context, g: JumpGlow) {
    ctx.data_mut(|d| d.insert_temp(jump_glow_id(), g));
    ctx.request_repaint();
}

/// True while a jump ring is alive (its own 5 s clock, no side effects).
/// The fade is an animation: the window hosting the ring - and the main
/// window, which draws the immediate editor viewports inside its own pass -
/// must not freeze while it plays, so this joins `windows_must_draw`.
pub(crate) fn jump_glow_active(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<JumpGlow>(jump_glow_id()))
        .is_some_and(|g| g.start.elapsed().as_secs_f32() <= 5.0)
}

/// True when a live glow is aimed at this exact card: the card list scrolls
/// to the ringed card the way it scrolls to the nav-selected one.
pub(crate) fn jump_glow_wants(ctx: &egui::Context, inner: usize, scope: &str, cid: &str) -> bool {
    ctx.data(|d| d.get_temp::<JumpGlow>(jump_glow_id())).is_some_and(|g| {
        g.start.elapsed().as_secs_f32() <= 5.0
            && g.inner == inner
            && g.scope == scope
            && g.cid.as_deref() == Some(cid)
    })
}

/// True when a live glow is aimed at this card AND asks for its response-curve
/// section (the curve click): the section publishes its rect and scrolls
/// itself into view for the ring.
pub(crate) fn jump_glow_wants_curve(
    ctx: &egui::Context,
    inner: usize,
    scope: &str,
    cid: &str,
) -> bool {
    ctx.data(|d| d.get_temp::<JumpGlow>(jump_glow_id())).is_some_and(|g| {
        g.curve
            && g.start.elapsed().as_secs_f32() <= 5.0
            && g.inner == inner
            && g.scope == scope
            && g.cid.as_deref() == Some(cid)
    })
}

/// Age the live jump glow: `None` when absent (and cleared once spent).
/// Keeps the repaints coming, so the fade animates.
pub(crate) fn jump_glow_age(ctx: &egui::Context) -> Option<(JumpGlow, f32)> {
    let g = ctx.data(|d| d.get_temp::<JumpGlow>(jump_glow_id()))?;
    let age = g.start.elapsed().as_secs_f32();
    if age > 5.0 {
        ctx.data_mut(|d| d.remove_temp::<JumpGlow>(jump_glow_id()));
        return None;
    }
    ctx.request_repaint();
    // The editors are immediate viewports: they draw inside the parent's
    // pass, so the child's own repaint request is not enough to keep the
    // fade running - wake the parent too, or the ring stalls the moment
    // the mouse leaves the window.
    let parent = ctx.parent_viewport_id();
    if parent != ctx.viewport_id() {
        ctx.request_repaint_of(parent);
    }
    Some((g, 1.0 - age / 5.0))
}

/// The card's global rect as the body published it THIS pass (the remapper
/// family's bodies publish every card's rect keyed by the card id), for a
/// jump ring on that exact card. `curve` asks for the card's response-curve
/// SECTION rect, published on the same channel under a `~curve` suffix.
fn jump_card_rect(
    ctx: &egui::Context,
    inner: usize,
    scope: &str,
    cid: &str,
    curve: bool,
) -> Option<egui::Rect> {
    let vp = ctx.viewport_id();
    let pass = ctx.cumulative_pass_nr();
    let cid = crate::mapping_overlay::jump_rect_cid(cid, curve);
    ctx.data(|d| {
        d.get_temp::<(u64, egui::Rect)>(egui::Id::new(("fxi_jump_card_rect", vp, inner, scope, &cid)))
    })
    .filter(|(p, r)| pass.saturating_sub(*p) <= 2 && r.is_finite())
    .map(|(_, r)| r)
}

/// Ring `rect` with the nav accent at strength `a` (the jump glow's fade).
fn paint_jump_ring(ctx: &egui::Context, host: egui::LayerId, view: egui::Rect, rect: egui::Rect, a: f32) {
    let accent = crate::widgets::NavHighlightStyle::of(ctx).accent;
    let [r, g, b, _] = accent.to_array();
    // The glow layer + cut (so the ring tucks under whatever stacks over the
    // host), WITHOUT the gamepad-nav opacity fade: this ring is a mouse click's
    // tour guide, and that fade drops to nothing while the pointer owns the
    // layout - which is exactly how the chip was clicked. Its own 5 s fade rides
    // `a` (bloom + stroke alpha below).
    let layer = crate::widgets::nav_glow_layer(
        ctx, egui::Order::Foreground, egui::Id::new("fxi_jump_glow_painter"), host);
    let painter = ctx.layer_painter(layer).with_clip_rect(view);
    crate::widgets::paint_nav_bloom(&painter, rect, accent, 5.0, 130.0 * a, 7.0, 6, 2.0, 1.0, 2.0);
    painter.rect_stroke(
        rect.expand(1.0),
        5.0,
        egui::Stroke::new(1.5_f32, egui::Color32::from_rgba_unmultiplied(r, g, b, (170.0 * a) as u8)),
        egui::StrokeKind::Outside,
    );
}

/// The live ring's global rect aimed at this Easy body: the card the chip
/// named, the layout item's own frame as fallback.
fn easy_jump_rect(
    ctx: &egui::Context,
    g: &JumpGlow,
    outer: egui_snarl::NodeId,
    canvas: &crate::canvas::Canvas,
    xform: egui::emath::TSTransform,
) -> Option<egui::Rect> {
    let item = canvas
        .snarl
        .get_node(outer)
        .and_then(|n| n.subpatch.as_ref())
        .and_then(|sp| sp.items.get(g.item))
        .map(|it| {
            let (lp, ls) = it.bbox();
            xform * egui::Rect::from_min_size(
                egui::pos2(lp[0], lp[1]),
                egui::vec2(ls[0].max(1.0), ls[1].max(1.0)),
            )
        });
    let rect = if g.curve {
        // The curve section; a collapsed card has no section - the card.
        g.cid
            .as_deref()
            .and_then(|cid| jump_card_rect(ctx, g.inner, g.scope, cid, true))
            .or_else(|| {
                g.cid
                    .as_deref()
                    .and_then(|cid| jump_card_rect(ctx, g.inner, g.scope, cid, false))
            })
    } else {
        g.cid
            .as_deref()
            .and_then(|cid| jump_card_rect(ctx, g.inner, g.scope, cid, false))
    };
    rect.or(item)
}

/// The Easy body's jump ring, in BODY-LOCAL space, for the panel's auto-scroll:
/// a chip click is the mouse, and the panel's nav-gated scroll never follows
/// the mouse - the landed card has to be revealed by its own path.
pub(crate) fn jump_glow_body_rect(
    ctx: &egui::Context,
    outer: egui_snarl::NodeId,
    canvas: &crate::canvas::Canvas,
    xform: egui::emath::TSTransform,
) -> Option<egui::Rect> {
    let g = ctx.data(|d| d.get_temp::<JumpGlow>(jump_glow_id()))?;
    if g.host != egui::Id::new(("easy", outer.0)).value()
        || g.start.elapsed().as_secs_f32() > 5.0
    {
        return None;
    }
    easy_jump_rect(ctx, &g, outer, canvas, xform).map(|r| xform.inverse() * r)
}

/// The Easy body's jump ring: the card the chip named, falling back to the
/// layout item's own rect when no card rect was published this pass (a body
/// that renders no card rows). Call after the body rendered, as
/// [`draw_requested_card_glow`] is.
pub(crate) fn draw_easy_jump_glow(
    ctx: &egui::Context,
    outer: egui_snarl::NodeId,
    canvas: &crate::canvas::Canvas,
    xform: egui::emath::TSTransform,
    host: egui::LayerId,
    view: egui::Rect,
) {
    let Some((g, a)) = jump_glow_age(ctx) else { return };
    if g.host != egui::Id::new(("easy", outer.0)).value() {
        return;
    }
    if let Some(r) = easy_jump_rect(ctx, &g, outer, canvas, xform) {
        paint_jump_ring(ctx, host, view, r, a);
    }
}

/// The I/O panel's jump ring: the digital-triggers row on the device's card,
/// its rect published by the card itself (the row's global rect, keyed in the
/// card-rect channel). Call after the panel rendered, clipped to its list.
pub(crate) fn draw_io_panel_jump_glow(
    ctx: &egui::Context,
    host: egui::LayerId,
    view: egui::Rect,
) {
    let Some((g, a)) = jump_glow_age(ctx) else { return };
    if g.host != io_jump_host() {
        return;
    }
    let rect = g
        .cid
        .as_deref()
        .and_then(|cid| jump_card_rect(ctx, g.inner, g.scope, cid, g.curve))
        .or_else(|| g.cid.as_deref().and_then(|cid| jump_card_rect(ctx, g.inner, g.scope, cid, false)));
    if let Some(r) = rect {
        paint_jump_ring(ctx, host, view, r, a);
    }
}

/// A canvas's jump ring: the card when the module's body published its rect
/// this pass, the node's own frame as answered by `node_rect` (which returns
/// `None` when the node lives on another canvas - ids are per-snarl). `salt`
/// is the canvas's view salt - the host the jump was requested against.
pub(crate) fn draw_canvas_jump_glow(
    ctx: &egui::Context,
    salt: u64,
    host: egui::LayerId,
    view: egui::Rect,
    node_rect: impl FnOnce(usize) -> Option<egui::Rect>,
) {
    let Some((g, a)) = jump_glow_age(ctx) else { return };
    if g.host != salt {
        return;
    }
    let rect = g
        .cid
        .as_deref()
        .and_then(|cid| jump_card_rect(ctx, g.inner, g.scope, cid, g.curve))
        .or_else(|| g.cid.as_deref().and_then(|cid| jump_card_rect(ctx, g.inner, g.scope, cid, false)))
        .or_else(|| node_rect(g.inner));
    if let Some(r) = rect {
        paint_jump_ring(ctx, host, view, r, a);
    }
}
