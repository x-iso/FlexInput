//! Where the RS / gyro cursor is allowed to go, and what it scrolls from there.
//!
//! The cursor exists to POINT at things: the spot on a response curve to add a
//! dot, the mapping card to enter, the border in a Touch Zones field. Beyond the
//! widget it is working on there is nothing it can point AT — so while the pad is
//! INSIDE a widget the driver keeps the pointer inside it:
//!
//! * in a curve's dots, the window is the **graph** — RT/LT add and delete where
//!   the cursor is, so a cursor that drifts off the graph is a trigger that does
//!   nothing;
//! * in a mapping-card list, the window is the **band of it the screen shows**,
//!   and a list that overflows scrolls under the pointer: park it against the
//!   band's edge and the cards glide up to meet it;
//! * anywhere deeper, the **widget's rect**, as its host shows it.
//!
//! While the pad walks the widgets the cursor roams the whole screen, as it
//! always did: pointing at a widget is how a widget gets entered, so a cursor
//! caged to the selected one would strand the walk.
//!
//! The windows come from channels the widgets publish as they render: the curve
//! graph's geometry (`nav_curve_geom_id`, read by the curve editors already), the
//! card list's visible band with its px-per-list-px scale
//! (`gp_nav_remap_viewport`), and the Easy body's per-item rects
//! (`gp_nav_item_rects`) / the config overlay's pin rects.

use super::*;

/// How deep the cursor has to get into a scrollable widget, in screen px from
/// its top / bottom edge, before the list starts moving.
pub(crate) const EDGE_SCROLL_BAND: f32 = 28.0;

/// The list's speed at the very edge, in screen px per second. Half-way into
/// the band is half of it, so the pointer's approach is a crawl and its park a
/// glide, and one gesture — moving the pointer — both aims the list and scrolls it.
pub(crate) const EDGE_SCROLL_SPEED: f32 = 340.0;

/// The window the RS / gyro cursor lives in this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NavCursorLock {
    /// The cursor's point stays inside this rect (screen space).
    pub bounds: egui::Rect,
    /// The list inside `bounds` the pointer can scroll, as the screen px per one
    /// of its own px (its on-screen scale). `None` = nothing to scroll.
    pub scroll: Option<f32>,
}

impl NavCursorLock {
    /// The cursor roams the whole window: no widget has claimed it, which is what
    /// it does while the pad walks the widgets.
    pub(crate) fn roaming(screen: egui::Rect) -> Self {
        Self { bounds: screen, scroll: None }
    }
}

/// Move the RS / gyro cursor one frame: the stick's accelerated push (above
/// `stick_min`, its deadzone floor) and the gyro's fine nudge (`gyro_fine` px/s
/// per normalized gyro unit), then the window.
///
/// Returns the new point and whether the stick moved it — the reticle's idle
/// timer runs off that, as it always did.
///
/// The config overlay passes `gyro_fine` 0.0: there the pad is aimed at the game,
/// and a gyro that never quite rests would fling the cursor across the pin by
/// itself.
pub(crate) fn nav_cursor_step(
    pos: egui::Pos2,
    stick: egui::Vec2,
    gyro: egui::Vec2,
    dt: f32,
    rs_max: f32,
    rs_exp: f32,
    gyro_fine: f32,
    stick_min: f32,
    bounds: egui::Rect,
) -> (egui::Pos2, bool) {
    let mut pos = pos;
    let mut moved = false;
    let mag = stick.length();
    if mag > stick_min {
        // Speed from the accelerated curve on the magnitude (slow start, fast late
        // when rs_exp > 1); stick +y is up, screen y grows down → negate y.
        let speed = rs_max * mag.clamp(0.0, 1.0).powf(rs_exp);
        let dir = stick / mag;
        pos += egui::vec2(dir.x, -dir.y) * speed * dt;
        moved = true;
    }
    // Gyro values are normalized dps/2000 (GYRO_REF_DPS), so a ~200°/s turn is
    // ≈0.1; `gyro_fine` turns that into a gentle nudge. `gyro` arrives as
    // (yaw, pitch): yaw is horizontal, pitch vertical, and screen y grows down.
    pos += egui::vec2(gyro.x, -gyro.y) * gyro_fine * dt;
    pos.x = pos.x.clamp(bounds.min.x, bounds.max.x);
    pos.y = pos.y.clamp(bounds.min.y, bounds.max.y);
    (pos, moved)
}

/// The window a widget's channels give a level: `graph` the curve graph its body
/// drew, `band` the card list's visible band with its scale, `widget` the widget
/// itself as its host shows it. Each level takes its own answer, the widget
/// covers the levels with no narrower rect of their own, and `roam` — the whole
/// screen — is what the walk gets, and the fallback when no channel answered.
pub(crate) fn nav_cursor_window(
    level: crate::gamepad_nav::EditLevel,
    graph: Option<egui::Rect>,
    band: Option<(egui::Rect, f32)>,
    widget: Option<egui::Rect>,
    roam: egui::Rect,
) -> NavCursorLock {
    use crate::gamepad_nav::EditLevel;
    // Walking the widgets is the cursor's roaming ground: its job there IS to
    // point at the widget to enter, so it has to reach every one of them.
    if level == EditLevel::Widget {
        return NavCursorLock::roaming(roam);
    }
    let on_screen = |r: egui::Rect| {
        let r = r.intersect(roam);
        (r.is_finite() && r.is_positive()).then_some(r)
    };
    let widget = widget.and_then(on_screen);
    // Inside a curve: its graph, which is where its dots are. Adding, deleting
    // and grabbing a dot are all cursor actions.
    if matches!(level, EditLevel::CurveDots | EditLevel::CurveDot) {
        if let Some(b) = graph.and_then(on_screen) {
            return NavCursorLock { bounds: b, scroll: None };
        }
    }
    // Inside a mapping-card list: the band of it the host shows, and the pointer
    // scrolls that list by standing against the band's edge.
    if matches!(
        level,
        EditLevel::RemapScroll | EditLevel::RemapCard | EditLevel::RemapMove | EditLevel::TzCards
    ) {
        if let Some((band, scale)) = band {
            let bounds = widget.map_or(band, |w| w.intersect(band));
            if let Some(b) = on_screen(bounds) {
                return NavCursorLock { bounds: b, scroll: Some(scale) };
            }
        }
    }
    // Anywhere deeper: the widget being edited, as its host shows it.
    match widget {
        Some(r) => NavCursorLock { bounds: r, scroll: None },
        None => NavCursorLock::roaming(roam),
    }
}

/// How far the list under a locked cursor travels this frame, in the list's OWN
/// px: the cursor sits within [`EDGE_SCROLL_BAND`] of `bounds`' top or bottom
/// edge, ramped linearly to [`EDGE_SCROLL_SPEED`] screen px/s at the edge.
/// `scale` is the screen px per list px, `dt` the frame's seconds. A cursor
/// between the two edges scrolls nothing: it is aiming, not paging.
pub(crate) fn nav_cursor_scroll_delta(cursor_y: f32, bounds: egui::Rect, scale: f32, dt: f32) -> f32 {
    let scale = if scale.is_finite() { scale } else { 0.0 };
    if scale.abs() < f32::EPSILON || !cursor_y.is_finite() || !bounds.is_finite() {
        return 0.0;
    }
    // A widget shorter than two bands has no room to aim in, so its middle
    // already counts as an edge: the pointer is never stranded on a short list.
    let band = EDGE_SCROLL_BAND.min(bounds.height() * 0.5);
    if band <= 0.0 {
        return 0.0; // a band with no height has no edges to stand against
    }
    let ramp = |depth: f32| (1.0 - (depth / band).clamp(0.0, 1.0)) * EDGE_SCROLL_SPEED * dt / scale;
    let (top, bottom) = (cursor_y - bounds.top(), bounds.bottom() - cursor_y);
    let want = if top <= band {
        -ramp(top) // the content follows the pointer down, so the offset shrinks
    } else if bottom <= band {
        ramp(bottom)
    } else {
        0.0
    };
    if want.is_finite() {
        want
    } else {
        0.0 // a widget that reported an absurd scale is not scrolled into NaN
    }
}

/// The viewport whose copy of a widget the pad is on: the config overlay's while
/// it owns nav, else the main window's. Both renderings of the same widget
/// publish their rects per viewport, and each viewport numbers its passes from
/// its own start — read a channel with the other viewport's pass and a live
/// rect looks stale, or a long-dead one looks fresh.
pub(crate) fn nav_cursor_view(on_overlay: bool) -> egui::ViewportId {
    if on_overlay {
        crate::canvas::viewer::config_overlay_viewport()
    } else {
        egui::ViewportId::ROOT
    }
}

/// Whether a rect a widget published is what it is drawing now: a body stamps
/// its rects as it renders them, so one from this pass or last is live, and an
/// older one is a rect left over from where the widget used to be — a tab
/// switched, a card list folded away. The cursor never locks to that.
pub(crate) fn nav_rect_is_fresh(published: u64, now: u64) -> bool {
    now.saturating_sub(published) <= 2
}

impl FlexInputApp {
    /// This frame's lock for the MAIN window's nav: `outer_id` the sub-patch
    /// Easy mode shows (and drives), the widget the one it has selected.
    pub(crate) fn nav_cursor_lock_for(
        &self,
        ctx: &egui::Context,
        outer_id: Option<egui_snarl::NodeId>,
    ) -> NavCursorLock {
        let screen = ctx.content_rect();
        let Some(outer_id) = outer_id else {
            return NavCursorLock::roaming(screen);
        };
        let widget = self.nav_selected_widget_rect(ctx, outer_id);
        self.nav_cursor_lock(ctx, outer_id, widget, screen)
    }

    /// The window the RS / gyro cursor belongs to while the pad works on the
    /// widget of `outer_id` — see [`nav_cursor_window`]. `widget` is that
    /// widget's rect on the screen as its host published it (`None` = the host
    /// has nothing to say); `roam` the whole screen it falls back to.
    pub(crate) fn nav_cursor_lock(
        &self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
        widget: Option<egui::Rect>,
        roam: egui::Rect,
    ) -> NavCursorLock {
        let level = self.gamepad_nav.edit_level;
        let inner = self.nav_selected_inner_node(outer_id);
        let graph = (matches!(
            level,
            crate::gamepad_nav::EditLevel::CurveDots | crate::gamepad_nav::EditLevel::CurveDot
        ))
        .then(|| inner.and_then(|i| self.nav_curve_geom(ctx, i).map(|g| g.0)))
        .flatten();
        let band = self.nav_card_list_band(ctx, outer_id);
        nav_cursor_window(level, graph, band, widget, roam)
    }

    /// One frame of the cursor: move it by the stick and the gyro inside its
    /// window, and say which window that was (`GamepadNav::cursor_bounds`).
    /// Returns whether the cursor is visible after the frame.
    pub(crate) fn nav_cursor_drive(
        &mut self,
        lock: NavCursorLock,
        roam: egui::Rect,
        stick: egui::Vec2,
        gyro: egui::Vec2,
        gyro_fine: f32,
        stick_min: f32,
        dt: f32,
    ) -> bool {
        let rs_max = self.settings.cursor_max_speed;
        let rs_exp = self.settings.cursor_accel;
        let gn = &mut self.gamepad_nav;
        if !gn.cursor_visible {
            // Seed in the middle of the window it is allowed in.
            gn.cursor_pos = lock.bounds.center();
        }
        let (pos, moved) = nav_cursor_step(
            gn.cursor_pos, stick, gyro, dt, rs_max, rs_exp, gyro_fine, stick_min, lock.bounds,
        );
        gn.cursor_pos = pos;
        if moved {
            gn.cursor_visible = true;
            gn.cursor_last_move = std::time::Instant::now();
        }
        if gn.cursor_visible && gn.cursor_last_move.elapsed().as_secs_f32() > 3.0 {
            gn.cursor_visible = false;
        }
        // Locked INSIDE a widget is said to the hosts, which then leave the page's
        // auto-scroll alone: the cursor is paging THAT widget there. Roaming the
        // screen it is None, and the layout follows the cursor, as it always did.
        gn.cursor_bounds = (lock.bounds != roam).then_some(lock.bounds);
        #[cfg(debug_assertions)]
        {
            // One line per change of window: which level, what rect, and whether
            // it pages a list. The window is assembled from four channels, so this
            // is the one place that says which answered.
            let sig = (lock.bounds, lock.scroll);
            if gn.cursor_window_logged != Some(sig) {
                gn.cursor_window_logged = Some(sig);
                eprintln!(
                    "[nav cursor] {:?} window {:.0?} scroll {:?}",
                    gn.edit_level, sig.0, sig.1,
                );
            }
        }
        gn.cursor_visible
    }

    /// Publish this frame's edge-scroll for a locked cursor, on the same channel
    /// the card list's auto-scroll uses (`nav_scroll_into_view`), so the body
    /// moves the list under the pointer. Returns whether the list moved — a
    /// cursor parked on an edge has to keep the frames coming.
    pub(crate) fn nav_publish_cursor_scroll(
        &self,
        ctx: &egui::Context,
        outer_id: Option<egui_snarl::NodeId>,
        lock: NavCursorLock,
        dt: f32,
    ) -> bool {
        let Some(scale) = lock.scroll else { return false };
        if !self.gamepad_nav.cursor_visible {
            return false;
        }
        let delta =
            nav_cursor_scroll_delta(self.gamepad_nav.cursor_pos.y, lock.bounds, scale, dt);
        if delta.abs() < 0.05 {
            return false;
        }
        let Some(outer_id) = outer_id else { return false };
        let Some(inner) = self.nav_selected_inner_node(outer_id) else {
            return false;
        };
        // A reveal the card list asks for itself, for a focus that just moved with
        // the d-pad, is published later in the frame on this same channel and so
        // wins: the pointer only scrolls when the pad's own steps are not asking.
        // The stamp is the pass of the viewport whose body consumes it — the
        // overlay counts its own, and the driver runs on the main window's.
        let vp = nav_cursor_view(self.nav_on_config_overlay(ctx));
        let pass = ctx.cumulative_pass_nr_for(vp);
        ctx.data_mut(|d| {
            d.insert_temp(
                egui::Id::new(("gp_nav_remap_scroll", vp, inner.0)),
                (pass, delta),
            )
        });
        true
    }

    /// The selected widget of `outer_id` on the screen, from the per-item rects
    /// the Easy body publishes for the cursor's hit-testing.
    fn nav_selected_widget_rect(
        &self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
    ) -> Option<egui::Rect> {
        let selected = self.nav_selected_item_index(outer_id)?;
        let (p, rects): (u64, Vec<(usize, egui::Rect)>) =
            ctx.data(|d| d.get_temp(egui::Id::new(("gp_nav_item_rects", outer_id.0))))?;
        // Stamped with the body's own viewport pass: this is the main-window path,
        // whose body is the root viewport.
        let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
        if !nav_rect_is_fresh(p, pass) {
            return None;
        }
        rects.into_iter().find(|(i, _)| *i == selected).map(|(_, r)| r)
    }

    /// The index the walk is on in `outer_id` — its `selected_item`, which is what
    /// the Easy body's published rects are keyed by.
    fn nav_selected_item_index(&self, outer_id: egui_snarl::NodeId) -> Option<usize> {
        let canvas = &self.tabs[self.active_tab].canvas;
        canvas.snarl.get_node(outer_id)?.subpatch.as_ref()?.selected_item
    }

    /// The visible band of the selected mapping widget's card list, on the screen,
    /// and the list's scale (screen px per one of its px) — both published by the
    /// cards as they render. The band is the list's own clip, already cut by
    /// whatever hosts it, so it is the part of the list the user can see.
    fn nav_card_list_band(
        &self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
    ) -> Option<(egui::Rect, f32)> {
        let inner = self.nav_selected_inner_node(outer_id)?;
        let scope = self.nav_remap_mappings_key(outer_id);
        let vp = nav_cursor_view(self.nav_on_config_overlay(ctx));
        let pass = ctx.cumulative_pass_nr_for(vp);
        ctx.data(|d| {
            d.get_temp::<(u64, egui::Rect, f32)>(egui::Id::new((
                "gp_nav_remap_viewport",
                vp,
                inner.0,
                scope,
            )))
        })
        .filter(|(p, r, s)| {
            nav_rect_is_fresh(*p, pass) && r.is_finite() && r.is_positive() && *s > 0.0
        })
        .map(|(_, r, s)| (r, s))
    }

    /// Whether the pad is on the config overlay's copy of the widgets: its own
    /// viewport, its own passes.
    pub(crate) fn nav_on_config_overlay(&self, ctx: &egui::Context) -> bool {
        crate::config_overlay::config_overlay_visible(ctx)
            && self.gamepad_nav.config_nav_sel.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gamepad_nav::EditLevel;

    /// The screen this app is drawn on.
    const SCREEN: egui::Rect =
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1200.0, 900.0));
    /// A curve widget's frame, and the graph inside it.
    const WIDGET: egui::Rect =
        egui::Rect::from_min_max(egui::pos2(200.0, 100.0), egui::pos2(600.0, 500.0));
    const GRAPH: egui::Rect =
        egui::Rect::from_min_max(egui::pos2(230.0, 120.0), egui::pos2(580.0, 420.0));
    /// A card list's visible band: 300 px wide, 400 tall, at (100, 100).
    const BAND: egui::Rect =
        egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(400.0, 500.0));

    /// Walking the widgets is the cursor's roaming ground: the user asked for the
    /// lock INSIDE a widget, and a cursor caged to the selected one would strand
    /// the walk — pointing at a widget is how a widget gets entered.
    #[test]
    fn a_cursor_at_the_walk_roams_as_it_always_did() {
        let lock = nav_cursor_window(EditLevel::Widget, None, None, Some(WIDGET), SCREEN);
        assert_eq!(lock.bounds, SCREEN, "the whole screen, not the selected widget");
        assert_eq!(lock.scroll, None, "and the layout, not a widget's list, pages it");
        // The overlay roams its monitor, which is wider than the main window.
        let mon = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(2560.0, 1440.0));
        assert_eq!(nav_cursor_window(EditLevel::Widget, None, None, Some(WIDGET), mon).bounds, mon);
    }

    /// Inside a curve the cursor's world is the graph: that is where its dots
    /// are, and a trigger pressed off the graph adds and deletes nothing.
    #[test]
    fn a_curve_gets_the_cursor_its_graph_and_nothing_else() {
        for level in [EditLevel::CurveDots, EditLevel::CurveDot] {
            let lock = nav_cursor_window(level, Some(GRAPH), None, Some(WIDGET), SCREEN);
            assert_eq!(lock.bounds, GRAPH, "{level:?} is the graph, not the widget around it");
        }
    }

    /// Inside a card list the cursor's world is the band the panel shows — the
    /// list's clip cut by the widget's frame — and it carries the list's scale so
    /// the pointer can scroll it. The cut matters: an entry left over from a
    /// taller card must not open the cursor onto the preset bar and the I/O panel.
    #[test]
    fn a_card_list_gets_the_cursor_its_visible_band() {
        let widget = egui::Rect::from_min_max(egui::pos2(150.0, 150.0), egui::pos2(350.0, 700.0));
        let lock = nav_cursor_window(EditLevel::RemapScroll, None, Some((BAND, 1.25)), Some(widget), SCREEN);
        assert_eq!(
            lock.bounds,
            egui::Rect::from_min_max(egui::pos2(150.0, 150.0), egui::pos2(350.0, 500.0)),
            "the band cut by the widget"
        );
        assert_eq!(lock.scroll, Some(1.25), "the list's scale travels with its band");
        for level in [EditLevel::RemapCard, EditLevel::RemapMove, EditLevel::TzCards] {
            let l = nav_cursor_window(level, None, Some((BAND, 1.0)), None, SCREEN);
            assert_eq!(l.bounds, BAND, "{level:?} pages the same list");
            assert_eq!(l.scroll, Some(1.0));
        }
        // A widget entirely off the list band has no overlap: no window.
        let gone = egui::Rect::from_min_max(egui::pos2(900.0, 900.0), egui::pos2(1000.0, 1000.0));
        assert!(!gone.intersect(BAND).is_positive(), "no overlap to lock to");
    }

    /// A level with no narrower rect of its own — a field being edited, a Touch
    /// Zones grid, an Area Mapper ring — is bounded by the widget it was entered in.
    #[test]
    fn editing_stays_in_the_widget_it_was_entered_to_edit() {
        for level in [EditLevel::Editing, EditLevel::TzLines, EditLevel::TzGrab] {
            let lock = nav_cursor_window(level, None, None, Some(WIDGET), SCREEN);
            assert_eq!(lock.bounds, WIDGET, "{level:?} is the widget");
            assert_eq!(lock.scroll, None);
        }
    }

    /// Nothing answered: the cursor roams the screen, as it did before any of
    /// this existed. A graph off this screen is no window either.
    #[test]
    fn a_widget_that_published_nothing_leaves_the_cursor_free() {
        let lock = nav_cursor_window(EditLevel::CurveDots, None, None, None, SCREEN);
        assert_eq!(lock.bounds, SCREEN);
        let offscreen = nav_cursor_window(
            EditLevel::CurveDots,
            Some(egui::Rect::from_min_max(egui::pos2(2000.0, 2000.0), egui::pos2(2100.0, 2100.0))),
            None,
            None,
            SCREEN,
        );
        assert_eq!(offscreen.bounds, SCREEN, "a graph off this screen is no window");
    }

    /// The frame's move: a full-deflection stick is clamped to the window in
    /// every direction, a stick at rest moves nothing, and the stick's own sign
    /// convention is the app's — stick +y is up the screen.
    #[test]
    fn a_cursor_runs_to_its_walls_and_stops_there() {
        // A strong, quick stick: 6000 px/s, 100 px a frame — a fifth of the
        // graph's width, so it reaches a wall within a few frames.
        let step = |at: egui::Pos2, x: f32, y: f32| {
            nav_cursor_step(
                at, egui::vec2(x, y), egui::Vec2::ZERO, 1.0 / 60.0,
                6000.0, 2.5, 0.0, 1e-3, GRAPH,
            )
        };
        let wall = |x: f32, y: f32| {
            let mut p = GRAPH.center();
            for _ in 0..12 {
                let (np, moved) = step(p, x, y);
                p = np;
                assert!(moved, "a held stick is a moved cursor");
            }
            p
        };
        assert_eq!(wall(1.0, 0.0).x, GRAPH.max.x, "pushed right, it stops at the graph's right edge");
        assert_eq!(wall(-1.0, 0.0).x, GRAPH.min.x);
        assert_eq!(wall(0.0, 1.0).y, GRAPH.min.y, "a stick pushed UP moves it up the screen");
        assert_eq!(wall(0.0, -1.0).y, GRAPH.max.y);
        let rest = step(GRAPH.center(), 0.0, 0.0);
        assert_eq!(rest.0, GRAPH.center(), "a stick at rest and no gyro moves nothing");
        assert!(!rest.1);
    }

    /// The gyro is the fine hand of the same cursor: it nudges, it is clamped by
    /// the window, and a pad lying flat on the table leaves the cursor exactly
    /// where it was.
    #[test]
    fn the_gyro_nudges_inside_the_window_and_stops_at_its_edge() {
        let at = |gyro: egui::Vec2, from: egui::Pos2| {
            nav_cursor_step(from, egui::Vec2::ZERO, gyro, 1.0 / 60.0, 6000.0, 2.5, 3000.0, 1e-3, GRAPH).0
        };
        let mid = GRAPH.center();
        let moved = at(egui::vec2(0.05, 0.0), mid);
        assert!(moved.x > mid.x && (moved.y - mid.y).abs() < 1e-3, "yaw moves it right: {moved}");
        assert_eq!(at(egui::Vec2::ZERO, mid), mid, "a pad at rest leaves it alone");
        assert_eq!(at(egui::vec2(0.0, -0.05), mid).y > mid.y, true, "pitch nose-down moves it down the screen");
        assert_eq!(at(egui::vec2(5.0, 0.0), mid).x, GRAPH.max.x, "a hard turn stops at the edge");
    }

    /// The pointer scrolls the list it is locked to, hardest at the edge and not
    /// at all in the middle — and it scrolls it the way the pointer points:
    /// against the bottom edge the content moves up, so the cards below come in.
    #[test]
    fn a_cursor_against_the_edge_glides_the_list_that_way() {
        let at = |y: f32| nav_cursor_scroll_delta(y, BAND, 1.0, 1.0 / 60.0);
        assert!(at(499.0) > 0.0, "the bottom edge reveals what is below: {}", at(499.0));
        assert!(at(101.0) < 0.0, "the top edge reveals what is above: {}", at(101.0));
        assert_eq!(at(300.0), 0.0, "in the middle it aims, it does not page");
        assert!(at(500.0) > at(490.0) && at(490.0) > at(470.0), "ramped up to the edge");
        assert!(at(460.0).abs() < f32::EPSILON, "past the band it stops: {}", at(460.0));
        let full = EDGE_SCROLL_SPEED / 60.0;
        assert!((at(500.0) - full).abs() < 1e-3, "{full} in one second at the edge: {}", at(500.0));
        assert!((at(486.0) - full * 0.5).abs() < 1e-3, "half speed half-way in: {}", at(486.0));
    }

    /// A list shorter than the band (two cards, a pin shrunk small) scrolls from
    /// its middle too, so a pointer on it is never stranded with nowhere to go.
    #[test]
    fn a_list_shorter_than_the_band_scrolls_from_its_middle() {
        let short = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(100.0, 30.0));
        let at = |y: f32| nav_cursor_scroll_delta(y, short, 1.0, 1.0 / 60.0);
        assert!(at(29.0) > 0.0, "the bottom half pushes the content up");
        assert!(at(1.0) < 0.0, "the top half pulls it down");
        assert!(at(10.0) < 0.0 && at(20.0) > 0.0, "no dead middle: its band is half its height");
        assert!(at(15.0).abs() < 1e-6, "and its exact centre is the balance, so it rests");
    }

    /// The delta is said in the LIST's px, so a pin drawn at half size moves
    /// twice as far for the same pointer depth — and a list that reports no scale,
    /// no height, or a nonsense cursor moves not at all, rather than running away
    /// into a huge number the body will clamp to its end.
    #[test]
    fn the_scroll_is_said_in_the_lists_own_pixels() {
        let dt = 1.0 / 60.0;
        let half = nav_cursor_scroll_delta(500.0, BAND, 0.5, dt);
        let full = nav_cursor_scroll_delta(500.0, BAND, 1.0, dt);
        assert!((half - 2.0 * full).abs() < 1e-4, "{half} vs {full}");
        assert_eq!(nav_cursor_scroll_delta(500.0, BAND, 0.0, dt), 0.0, "no scale, no scroll");
        assert_eq!(nav_cursor_scroll_delta(f32::NAN, BAND, 1.0, dt), 0.0, "a cursor that is no place");
        let flat = egui::Rect::from_min_max(egui::pos2(0.0, 10.0), egui::pos2(100.0, 10.0));
        assert_eq!(nav_cursor_scroll_delta(10.0, flat, 1.0, dt), 0.0, "no height, no edges to stand against");
        let tiny = nav_cursor_scroll_delta(500.0, BAND, f32::EPSILON * 1.5, dt);
        assert!(tiny.is_finite() && tiny > 0.0, "a runaway scale stays a distance: {tiny}");
    }

    /// A rect a widget published is its window only while the widget keeps
    /// drawing it. One from three passes on is a card list that has gone away —
    /// a tab switched, a list folded — and locking the cursor to where its cards
    /// used to be is a cage over whatever is there now.
    #[test]
    fn a_rect_is_the_window_only_while_its_widget_keeps_drawing_it() {
        for age in 0..=2u64 {
            assert!(nav_rect_is_fresh(1000 - age, 1000), "{age} passes old is this frame's drawing");
        }
        for age in 3..=200u64 {
            assert!(!nav_rect_is_fresh(1000 - age, 1000), "{age} passes old is a rect left behind");
        }
        assert!(nav_rect_is_fresh(99, 3), "and a viewport that has barely counted passes cannot call this frame's rect stale");
    }

    /// The pad is on ONE copy of a widget: the overlay's while it owns nav, else
    /// the main window's. A band read from the other copy is that other window's
    /// piece of the screen.
    #[test]
    fn the_band_is_read_from_the_copy_the_pad_is_on() {
        assert_eq!(nav_cursor_view(false), egui::ViewportId::ROOT, "walking the Easy body");
        assert_ne!(
            nav_cursor_view(true),
            egui::ViewportId::ROOT,
            "the overlay draws in a viewport of its own, over the game"
        );
    }
}
