//! Response Curve / Vec Response Curve / Two-way Response Curve bodies.

use super::*;
use flexinput_engine::eval::{TwowayHyst, TWOWAY_HYST_MAX_PCT};

/// AutoMap Response Curve / AutoMap Two-way Curve: the plain curve's body, run
/// on the signal picked in the header (see `curve_ui_module_id`).
pub(crate) fn show_automap_curve_body(
    node_id: NodeId,
    inputs: &[InPin],
    outputs: &[OutPin],
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    body_w: f32,
    body_h: f32,
) -> bool {
    let Some(node) = snarl.get_node(node_id) else { return false };
    match curve_ui_module_id(node) {
        "module.vec_response_curve"    => show_vec_response_curve_body(node_id, inputs, outputs, ui, snarl, body_w, body_h),
        "module.twoway_response_curve" => show_twoway_response_curve_body(node_id, inputs, outputs, ui, snarl, body_w, body_h),
        _                              => show_response_curve_body(node_id, inputs, outputs, ui, snarl, body_w, body_h),
    }
}

pub(crate) fn show_response_curve_body(
    node_id: NodeId,
    _inputs: &[InPin],
    _outputs: &[OutPin],
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    body_w: f32,
    body_h: f32,
) -> bool {
    // Curve graphs intentionally do NOT force vsync repaint. The curve
    // itself is static and the only animated element is the input/output
    // tracer dot, which is plenty smooth at the user's chosen base
    // Repaint rate (30 Hz is imperceptibly different from 60 Hz for a
    // single moving dot). Forcing vsync here previously was the main
    // reason a multi-curve Easy patch sat at 17 % CPU — every visible
    // curve ratcheted the whole window up to monitor refresh rate.
    // ── Initialise params on first use ────────────────────────────────────────
    let needs_init = snarl.get_node(node_id).map(|n| !n.params.contains_key("points")).unwrap_or(false);
    if needs_init {
        if let Some(node) = snarl.get_node_mut(node_id) {
            node.params.insert("points".into(), serde_json::json!([[0.0, 0.0], [1.0, 1.0]]));
            node.params.insert("biases".into(),  serde_json::json!([0.0]));
            node.params.insert("absolute".into(), Value::Bool(true));
            node.params.insert("in_min".into(),   serde_json::json!(-1.0));
            node.params.insert("in_max".into(),   serde_json::json!( 1.0));
            node.params.insert("out_min".into(),  serde_json::json!(-1.0));
            node.params.insert("out_max".into(),  serde_json::json!( 1.0));
            node.params.insert("grid_x".into(),   serde_json::json!(4i64));
            node.params.insert("grid_y".into(),   serde_json::json!(4i64));
            node.params.insert("snap".into(),     Value::Bool(false));
            node.params.insert("scale_t".into(),  serde_json::json!(0.0f64));
            node.params.insert("trail_ms".into(), serde_json::json!(300i64));
        }
    }

    // ── Read params ───────────────────────────────────────────────────────────
    let (points, biases, absolute, in_min, in_max, out_min, out_max, grid_x, grid_y, snap, scale_t, trail_ms, show_scaled_grid, show_grid_labels) = snarl
        .get_node(node_id)
        .map(|n| {
            let pts: Vec<[f32; 2]> = n.params.get("points")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|p| {
                    let a = p.as_array()?;
                    Some([a.get(0)?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
                }).collect())
                .unwrap_or_else(|| vec![[0.0, 0.0], [1.0, 1.0]]);
            let bss: Vec<f32> = n.params.get("biases")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|b| b.as_f64().map(|f| f as f32)).collect())
                .unwrap_or_default();
            let abs  = n.params.get("absolute").and_then(|v| v.as_bool()).unwrap_or(true);
            let i0   = n.params.get("in_min") .and_then(|v| v.as_f64()).unwrap_or(-1.0) as f32;
            let i1   = n.params.get("in_max") .and_then(|v| v.as_f64()).unwrap_or( 1.0) as f32;
            let o0   = n.params.get("out_min").and_then(|v| v.as_f64()).unwrap_or(-1.0) as f32;
            let o1   = n.params.get("out_max").and_then(|v| v.as_f64()).unwrap_or( 1.0) as f32;
            let gx   = n.params.get("grid_x").and_then(|v| v.as_i64()).unwrap_or(4).max(1) as usize;
            let gy   = n.params.get("grid_y").and_then(|v| v.as_i64()).unwrap_or(4).max(1) as usize;
            let sn   = n.params.get("snap").and_then(|v| v.as_bool()).unwrap_or(false);
            let sc   = n.params.get("scale_t").and_then(|v| v.as_f64()).map(|f| f as f32)
                .unwrap_or_else(|| match n.params.get("in_scale").and_then(|v| v.as_i64()).unwrap_or(0) {
                    1 => -0.5, 2 => 0.5, _ => 0.0,
                });
            let tm   = n.params.get("trail_ms").and_then(|v| v.as_i64()).unwrap_or(300).clamp(0, TRAIL_MS_MAX);
            let ssg  = n.params.get("show_scaled_grid").and_then(|v| v.as_bool()).unwrap_or(false);
            let sgl  = n.params.get("show_grid_labels").and_then(|v| v.as_bool()).unwrap_or(MotionUnit::of(n).is_some());
            (pts, bss, abs, i0, i1, o0, o1, gx, gy, sn, sc, tm, ssg, sgl)
        })
        .unwrap_or_else(|| (vec![[0.0, 0.0], [1.0, 1.0]], vec![], true, -1.0, 1.0, -1.0, 1.0, 4, 4, false, 0.0f32, 300, false, false));

    let n_channels = snarl.get_node(node_id).map(curve_channels).unwrap_or(1);
    let legend = snarl.get_node(node_id).and_then(curve_channel_labels);
    let live_inputs: Vec<Option<f32>> = (0..n_channels)
        .map(|ch| snarl.get_node(node_id)
            .and_then(|n| n.extra.last_signals.get(ch)?.as_ref())
            .map(sig_f32))
        .collect();

    // A motion pick runs on the whole sensor and shows only its view of it.
    let view = CurveView::resolve(snarl.get_node(node_id), absolute, scale_t, [in_min, in_max, out_min, out_max]);
    let (x_lo, x_hi) = (view.x_lo, view.x_hi);
    let (y_lo, y_hi) = (view.y_lo, view.y_hi);
    let x_range = x_hi - x_lo;
    let y_range = y_hi - y_lo;

    let mut new_points   = points.clone();
    let mut new_biases   = biases.clone();
    let mut pts_changed  = false;
    let mut bias_changed = false;

    let mut curve_graph_rect: Option<egui::Rect> = None;
    ui.vertical(|ui| {
        // The graph is what the module's corner grip sizes (`kit::Surface`): it had a grip
        // of its own in its corner, and a size kept in egui's memory rather than the patch.
        let mut surface = super::kit::Surface::begin(ui, node_id, body_w, body_h, egui::vec2(120.0, 100.0));
        // ── Graph ─────────────────────────────────────────────────────────────
        ui.allocate_ui(surface.size, |ui| {
                let (rect, bg_resp) =
                    ui.allocate_exact_size(ui.available_size(), egui::Sense::click());
                curve_graph_rect = Some(rect);
                let painter = ui.painter_at(rect);

                let c2s = |x: f32, y: f32| egui::pos2(
                    rect.left() + (x - x_lo) / x_range * rect.width(),
                    rect.bottom() - (y - y_lo) / y_range * rect.height(),
                );
                let s2c = |pos: egui::Pos2| -> [f32; 2] {[
                    x_lo + (pos.x - rect.left()) / rect.width() * x_range,
                    y_lo + (rect.bottom() - pos.y) / rect.height() * y_range,
                ]};
                // Publish geometry for gamepad-nav (graph↔screen mapping), using
                // the same temp ids the multi-channel curve body uses. The rect
                // is transformed to GLOBAL (screen) space — in Easy mode the body
                // renders on a scaled/scrolled sub-layer, so the raw rect is in
                // body-local coords and would never match the screen-space cursor.
                let pass = ui.ctx().cumulative_pass_nr();
                let to_global = ui.ctx().layer_transform_to_global(ui.layer_id())
                    .unwrap_or(egui::emath::TSTransform::IDENTITY);
                let screen_rect = to_global * rect;
                crate::canvas::viewer::publish_nav_curve_geom(ui.ctx(), node_id.0, (pass, screen_rect, x_lo, x_hi, y_lo, y_hi));
                // Read the nav-selected dot (pass, idx, editing) for the highlight.
                let nav_sel: Option<(u64, usize, bool)> = ui.ctx()
                    .data(|d| d.get_temp(egui::Id::new(("gp_nav_curve_sel", node_id.0))));
                let nav_sel_dot: Option<usize> = nav_sel
                    .filter(|(p, _, _)| crate::widgets::nav_pass_matches(ui.ctx(), *p))
                    .map(|(_, i, _)| i);
                // Compute grid node positions (including 0 and 1 endpoints) in
                // normalized [0,1] graph space, with redistribution of crowded lines.
                // In bidirectional mode (not absolute) scaling is applied symmetrically
                // from the centre (u=0.5 = value 0) outward, so each half is scaled
                // independently then merged.
                let redistribute = |mut nodes: Vec<f32>, n: usize| -> Vec<f32> {
                    let min_gap = 1.0f32 / n as f32 * 0.5;
                    for _ in 0..n {
                        nodes.sort_by(|a, b| a.partial_cmp(b).unwrap());
                        let crowded = (1..nodes.len().saturating_sub(1))
                            .filter(|&i| (nodes[i]-nodes[i-1]).min(nodes[i+1]-nodes[i]) < min_gap)
                            .min_by(|&a, &b| {
                                let ga = (nodes[a]-nodes[a-1]).min(nodes[a+1]-nodes[a]);
                                let gb = (nodes[b]-nodes[b-1]).min(nodes[b+1]-nodes[b]);
                                ga.partial_cmp(&gb).unwrap()
                            });
                        let Some(ci) = crowded else { break; };
                        nodes.remove(ci);
                        let (li, _) = nodes.windows(2).enumerate()
                            .max_by(|(_, a), (_, b)| (a[1]-a[0]).partial_cmp(&(b[1]-b[0])).unwrap())
                            .unwrap();
                        nodes.insert(li + 1, (nodes[li] + nodes[li+1]) * 0.5);
                    }
                    nodes.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    nodes
                };
                let scaled_grid_positions = |n: usize| -> Vec<f32> {
                    if n == 0 { return vec![0.0, 1.0]; }
                    if !show_scaled_grid {
                        return (0..=n).map(|i| i as f32 / n as f32).collect();
                    }
                    if absolute {
                        // One-sided: scale the full [0,1] range (Log→dense near max).
                        let nodes = (0..=n).map(|i| {
                            let t = i as f32 / n as f32;
                            1.0 - curve_scale_inv(1.0 - t, scale_t)
                        }).collect();
                        redistribute(nodes, n)
                    } else {
                        // Bipolar: every line where its distance from the centre lands under the scale,
                        // on its own side. An odd count has no line on the centre and is still the same
                        // either side of it - split into a short half and a long one, as this was, an odd
                        // grid was scaled as if the graph began at a corner.
                        let mut nodes: Vec<f32> = (0..=n).map(|i| {
                            let v = 2.0 * i as f32 / n as f32 - 1.0;
                            let s = 1.0 - curve_scale_inv(1.0 - v.abs(), scale_t);
                            0.5 + v.signum() * s * 0.5
                        }).collect();
                        nodes.sort_by(|a, b| a.partial_cmp(b).unwrap());
                        nodes
                    }
                };
                let snap_nodes_x = scaled_grid_positions(grid_x);
                let snap_nodes_y = scaled_grid_positions(grid_y);

                let do_snap = |x: f32, y: f32| -> (f32, f32) {
                    if !snap { return (x, y); }
                    let u = ((x - x_lo) / x_range).clamp(0.0, 1.0);
                    let v = ((y - y_lo) / y_range).clamp(0.0, 1.0);
                    let snap_u = snap_nodes_x.iter().copied()
                        .min_by(|a, b| (a - u).abs().partial_cmp(&(b - u).abs()).unwrap())
                        .unwrap_or(u);
                    let snap_v = snap_nodes_y.iter().copied()
                        .min_by(|a, b| (a - v).abs().partial_cmp(&(b - v).abs()).unwrap())
                        .unwrap_or(v);
                    snap_point(x, y, (x_lo + snap_u * x_range, y_lo + snap_v * y_range),
                        &snap_nodes_x, &snap_nodes_y, (x_lo, x_range, y_lo, y_range), true)
                };
                publish_nav_curve_snap(ui.ctx(), node_id, snap, &snap_nodes_x, &snap_nodes_y, (x_lo, x_range, y_lo, y_range), true);

                painter.rect_filled(rect, 2.0, crate::settings::tinted(GRAPH_BG_DEFAULT));

                let grid_x_positions: Vec<f32> = (1..grid_x)
                    .map(|i| x_lo + snap_nodes_x[i] * x_range)
                    .collect();
                let grid_y_positions: Vec<f32> = (1..grid_y)
                    .map(|i| y_lo + snap_nodes_y[i] * y_range)
                    .collect();

                let (grid_faint, grid_axis) = graph_grid_colors(None);
                let gs = egui::Stroke::new(0.5_f32, grid_faint);
                let gs = if curve_grid_shown(snarl, node_id, None) { gs } else { egui::Stroke::NONE };
                for &x in &grid_x_positions {
                    painter.line_segment([c2s(x, y_lo), c2s(x, y_hi)], gs);
                }
                for &y in &grid_y_positions {
                    painter.line_segment([c2s(x_lo, y), c2s(x_hi, y)], gs);
                }
                if let Some((a, b)) = identity_span(x_lo, x_hi, y_lo, y_hi) { painter.line_segment([c2s(a, a), c2s(b, b)], egui::Stroke::new(0.5_f32, grid_axis)); }

                // Labels: show the real input/output value at each grid line.
                // Graph x is the SCALED domain (curve_scale maps real→graph), so
                // the real value at graph position x is curve_scale_inv(x) * abs_max
                // for abs mode, or sign*curve_scale_inv(|x|)*abs_max for bipolar.
                let mut label_inset = egui::Vec2::ZERO;
                if show_grid_labels {
                    let xs = grid_x_positions.iter().map(|&x| c2s(x, y_hi).x).zip(view.labels_in(&grid_x_positions));
                    let ys = grid_y_positions.iter().map(|&y| c2s(x_lo, y).y).zip(view.labels_out(&grid_y_positions));
                    label_inset = paint_axis_labels(&painter, rect, xs.collect(), ys.collect());
                }

                if new_points.len() >= 2 {
                    let steps = 120usize;
                    let curve_pts: Vec<egui::Pos2> = (0..=steps)
                        .map(|i| {
                            let x = x_lo + x_range * i as f32 / steps as f32;
                            let y = sample_curve(&new_points, x, &new_biases).clamp(y_lo, y_hi);
                            c2s(x, y)
                        })
                        .collect();
                    for w in curve_pts.windows(2) {
                        painter.line_segment([w[0], w[1]],
                            egui::Stroke::new(1.5_f32, crate::settings::tinted_gray(200)));
                    }
                }
                // A layer on screen changing the curve: its curve over this one, in its
                // colour, so the difference shows.
                if let Some((lp, lb, color)) = crate::layers::curve_tint(ui.ctx(), node_id.0, &new_points, &new_biases) {
                    let steps = 120usize;
                    let pts: Vec<egui::Pos2> = (0..=steps)
                        .map(|i| {
                            let x = x_lo + x_range * i as f32 / steps as f32;
                            c2s(x, sample_curve(&lp, x, &lb).clamp(y_lo, y_hi))
                        })
                        .collect();
                    painter.add(egui::Shape::line(pts, egui::Stroke::new(2.0_f32, color)));
                }

                // Bias handles show on mouse Alt OR when the gamepad driver is in
                // bias mode this frame (hold-North in CurveDot level).
                let nav_bias = ui.ctx().data(|d|
                    d.get_temp::<u64>(egui::Id::new(("gp_nav_curve_bias", node_id.0))))
                    .map_or(false, |p| crate::widgets::nav_pass_matches(ui.ctx(), p));
                let alt_held = ui.input(|i| i.modifiers.alt) || nav_bias;
                let mut bends = crate::touch::BendFingers::begin(ui, ui.id().with(("bends", node_id)));
                if (alt_held || bends.exposed()) && new_points.len() >= 2 {
                    while new_biases.len() < new_points.len() - 1 { new_biases.push(0.0); }
                    for seg in 0..(new_points.len() - 1) {
                        let mid_x = (new_points[seg][0] + new_points[seg + 1][0]) * 0.5;
                        let mid_y = sample_curve(&new_points, mid_x, &new_biases).clamp(y_lo, y_hi);
                        let hpos  = c2s(mid_x, mid_y);
                        // A zoomed graph (a motion pick's view) leaves points outside it: no
                        // hidden handle may catch clicks meant for whatever is drawn there.
                        if !rect.expand(8.0).contains(hpos) { continue; }
                        let hid   = ui.id().with(("bias_h", node_id, seg));
                        let hresp = ui.interact(
                            egui::Rect::from_center_size(hpos, egui::Vec2::splat(14.0)),
                            hid, egui::Sense::click_and_drag());
                        let finger = bends.finger(ui, hresp.id, hpos);
                        if hresp.double_clicked() {
                            new_biases[seg] = 0.0;
                            bias_changed = true;
                        } else if hresp.dragged() || finger.is_some() {
                            let dy = -(hresp.drag_delta().y + finger.unwrap_or(0.0)) / rect.height() * y_range;
                            new_biases[seg] = (new_biases[seg] + dy).clamp(-2.0, 2.0);
                            bias_changed = true;
                        }
                        let hcol = if hresp.hovered() || hresp.dragged() || finger.is_some() {
                            Color32::from_rgb(255, 220, 50)
                        } else {
                            Color32::from_rgb(180, 140, 20)
                        };
                        painter.circle_filled(hpos, bends.dot_radius(4.0), hcol);
                        painter.circle_stroke(hpos, bends.dot_radius(4.0),
                            egui::Stroke::new(1.0_f32, crate::settings::tinted_gray(100)));
                    }
                }

                let mut remove_idx: Option<usize> = None;
                let mut point_down = false;
                for i in 0..new_points.len() {
                    let [px, py] = new_points[i];
                    let screen   = c2s(px, py);
                    // A zoomed graph (a motion pick's view) leaves points outside it: no
                    // hidden handle may catch clicks meant for whatever is drawn there.
                    if !rect.expand(8.0).contains(screen) { continue; }
                    let pt_id    = ui.id().with(("cpt", node_id, i));
                    let pt_resp  = ui.interact(
                        egui::Rect::from_center_size(screen, egui::Vec2::splat(12.0)),
                        pt_id, egui::Sense::click_and_drag());
                    point_down |= pt_resp.is_pointer_button_down_on() || pt_resp.dragged();

                    let origin_id = ui.id().with(("crv_pt_origin_inline", node_id, i));
                    if pt_resp.drag_started() && !alt_held {
                        ui.ctx().data_mut(|d| d.insert_temp(origin_id, [px, py, 0.0f32, 0.0f32]));
                    }
                    if pt_resp.dragged() && !alt_held {
                        let prev = ui.ctx().data(|d| d.get_temp::<[f32;4]>(origin_id))
                            .unwrap_or([px, py, 0.0, 0.0]);
                        let dd  = pt_resp.drag_delta();
                        let acc_x_px = prev[2] + dd.x;
                        let acc_y_px = prev[3] + dd.y;
                        ui.ctx().data_mut(|d| d.insert_temp(origin_id, [prev[0], prev[1], acc_x_px, acc_y_px]));
                        let nx_raw = prev[0] + acc_x_px * x_range / rect.width();
                        let ny_raw = prev[1] - acc_y_px * y_range / rect.height();
                        let lo_x   = new_points.get(i.wrapping_sub(1)).map(|p| p[0] + 0.001).unwrap_or(x_lo);
                        let hi_x   = new_points.get(i + 1).map(|p| p[0] - 0.001).unwrap_or(x_hi);
                        let (sx, sy) = do_snap(nx_raw, ny_raw);
                        new_points[i] = [sx.clamp(lo_x, hi_x), sy.clamp(y_lo, y_hi)];
                        pts_changed = true;
                    }
                    if pt_resp.drag_stopped() {
                        ui.ctx().data_mut(|d| d.remove_temp::<[f32;4]>(origin_id));
                    }
                    // Double-click: onto the 1:1 line — output equal to its input.
                    if pt_resp.double_clicked() {
                        let lo = if absolute { 0.0 } else { -1.0 };
                        new_points[i][1] = new_points[i][0].clamp(lo, 1.0);
                        pts_changed = true;
                    }
                    if new_points.len() > 2 { bends.removal_ring(ui, &pt_resp, screen); }
                    if pt_resp.secondary_clicked() && !bends.keeps_point(ui, &pt_resp) && new_points.len() > 2 {
                        remove_idx = Some(i);
                        pts_changed = true;
                    }
                    // Gamepad-nav selected dot: accent glow ring so the user can
                    // see which point is targeted for move/delete.
                    if nav_sel_dot == Some(i) {
                        let accent = ui.visuals().selection.stroke.color;
                        let [r, g, b, _] = accent.to_array();
                        for k in 1..=4 {
                            let rad = 6.0 + k as f32 * 2.5;
                            let a = (120.0 * (1.0 - k as f32 / 5.0)) as u8;
                            painter.circle_stroke(screen, rad,
                                egui::Stroke::new(2.0_f32, Color32::from_rgba_unmultiplied(r, g, b, a)));
                        }
                        painter.circle_stroke(screen, 7.0, egui::Stroke::new(2.0_f32, accent));
                    }
                    let nav_here = nav_sel_dot == Some(i);
                    let col = if pt_resp.hovered() || pt_resp.dragged() || nav_here { Color32::WHITE } else { crate::settings::tinted_gray(190) };
                    painter.circle_filled(screen, 5.0, col);
                    painter.circle_stroke(screen, 5.0, egui::Stroke::new(1.0_f32, crate::settings::tinted_gray(80)));
                    // The dot's output value: always with the grid labels, else while handled.
                    if show_grid_labels || pt_resp.hovered() || pt_resp.dragged() {
                        paint_point_value(&painter, rect, screen, view.value_out(py));
                    }
                }

                bends.finish(ui, point_down);
                if let Some(idx) = remove_idx { curve_remove_point(&mut new_points, &mut new_biases, idx); }
                if bg_resp.double_clicked() {
                    if let Some(pos) = bg_resp.interact_pointer_pos() {
                        let [gx_raw, gy_raw] = s2c(pos);
                        let (gx_sn, gy_sn)   = do_snap(gx_raw, gy_raw);
                        let gx = gx_sn.clamp(x_lo, x_hi);
                        let gy = gy_sn.clamp(y_lo, y_hi);
                        let idx = new_points.partition_point(|p| p[0] < gx);
                        curve_insert_point(&mut new_points, &mut new_biases, idx, [gx, gy]);
                        pts_changed = true;
                    }
                }

                // Live-position trails — trail_ms history, y always recomputed
                // from the live curve so dragging control points leaves no streaks.
                // With a layer morphing the shape, the dot and its trail ride that
                // morphing curve - the coloured line drawn above - not the patch's own.
                let live = crate::layers::curve_tint(ui.ctx(), node_id.0, &new_points, &new_biases);
                let (lpt, lbi) = match &live {
                    Some((p, b, _)) => (p.as_slice(), b.as_slice()),
                    None => (new_points.as_slice(), new_biases.as_slice()),
                };
                let abs_max   = view.in_max.abs().max(f32::EPSILON);
                let trail_dur = std::time::Duration::from_millis(trail_ms as u64);
                let now       = std::time::Instant::now();
                let mut has_active = false;
                for (ch, raw_opt) in live_inputs.iter().enumerate() {
                    let Some(raw) = raw_opt else { continue; };
                    has_active = true;
                    let graph_x = if absolute {
                        curve_scale((raw.abs() / abs_max).clamp(0.0, 1.0), scale_t)
                    } else {
                        let in_range = (view.in_max - view.in_min).abs().max(f32::EPSILON);
                        let norm     = ((raw - view.in_min) / in_range * 2.0 - 1.0).clamp(-1.0, 1.0);
                        let sign     = if norm < 0.0 { -1.0f32 } else { 1.0 };
                        sign * curve_scale(norm.abs(), scale_t)
                    };
                    // Store only graph_x; y is recomputed at draw time from the current curve.
                    type Trail = std::collections::VecDeque<(f32, std::time::Instant)>;
                    let trail_id = ui.id().with(("trail", node_id, ch as u32));
                    let mut trail: Trail = ui.data(|d| d.get_temp::<Trail>(trail_id).clone().unwrap_or_default());
                    if trail_ms > 0 {
                        push_trail_sample(&mut trail, graph_x, now, trail_dur);
                        while trail.front().map(|&(_, t)| now.duration_since(t) > trail_dur).unwrap_or(false) {
                            trail.pop_front();
                        }
                    } else {
                        trail.clear();
                    }
                    let trail_pts: Vec<(f32, std::time::Instant)> = trail.iter().cloned().collect();
                    ui.data_mut(|d| d.insert_temp(trail_id, trail));
                    let ch_col = MULTI_COLORS[ch % MULTI_COLORS.len()];
                    for w in trail_pts.windows(2) {
                        let (x0, _)  = w[0];
                        let (x1, t1) = w[1];
                        let age   = now.duration_since(t1).as_secs_f32() / trail_dur.as_secs_f32();
                        let alpha = ((1.0 - age.clamp(0.0, 1.0)) * 220.0) as u8;
                        let col   = Color32::from_rgba_unmultiplied(ch_col.r(), ch_col.g(), ch_col.b(), alpha);
                        let steps = (((x1 - x0).abs() / x_range * 80.0) as usize).max(1);
                        let x0_y  = sample_curve(lpt, x0, lbi).clamp(y_lo, y_hi);
                        let mut prev = c2s(x0, x0_y);
                        for s in 1..=steps {
                            let t  = s as f32 / steps as f32;
                            let ix = x0 + (x1 - x0) * t;
                            let iy = sample_curve(lpt, ix, lbi).clamp(y_lo, y_hi);
                            let next = c2s(ix, iy);
                            painter.line_segment([prev, next], egui::Stroke::new(1.5_f32, col));
                            prev = next;
                        }
                    }
                    let graph_y = sample_curve(lpt, graph_x, lbi).clamp(y_lo, y_hi);
                    let head_col = Color32::from_rgba_unmultiplied(ch_col.r(), ch_col.g(), ch_col.b(), 220);
                    painter.circle_filled(c2s(graph_x, graph_y), 3.5, head_col);
                }
                if has_active {
                    request_repaint_throttled(ui.ctx());
                }
                if let Some(labels) = legend {
                    paint_curve_legend(&painter, rect, labels, label_inset, |ch| MULTI_COLORS[ch % MULTI_COLORS.len()]);
                }
                // Live reading at the mouse or gamepad cursor, with the labels.
                if show_grid_labels && !ui.input(|i| i.pointer.any_down()) {
                    if let Some(at) = graph_reading_pos(ui, rect, bg_resp.hover_pos()) {
                        paint_cursor_reading(&painter, rect, at, (x_lo, x_hi, y_lo, y_hi),
                            |x| sample_curve(lpt, x, lbi),
                            |gx, gy| format!("{}  →  {}", view.value_in(gx), view.value_out(gy)));
                    }
                }

                // Right-click on empty graph space → save/load/copy/paste/reset
                // (same handlers the header buttons use, so file format and
                // semantics are identical). A right-click on a control point
                // is captured by `pt_resp.secondary_clicked()` above, so this
                // menu only opens for clicks on graph background. On success
                // we resync the local working buffers so the writeback block
                // below doesn't clobber the change.
                let mut menu_mutated = false;
                crate::touch::context_menu(&bg_resp, |ui| {
                    if curve_context_menu(ui, node_id, snarl, None) {
                        menu_mutated = true;
                    }
                });
                if menu_mutated {
                    if let Some(node) = snarl.get_node(node_id) {
                        let (pk, bk) = curve_param_keys(node);
                        new_points = node.params.get(pk).and_then(|v| v.as_array())
                            .map(|arr| arr.iter().filter_map(|p| {
                                let a = p.as_array()?;
                                Some([a.get(0)?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
                            }).collect())
                            .unwrap_or_else(|| vec![[0.0, 0.0], [1.0, 1.0]]);
                        new_biases = node.params.get(bk).and_then(|v| v.as_array())
                            .map(|arr| arr.iter().filter_map(|b| b.as_f64().map(|f| f as f32)).collect())
                            .unwrap_or_default();
                    }
                    pts_changed = false;
                    bias_changed = false;
                }
            });

        // ── Write back curve points / biases ──────────────────────────────────
        if pts_changed || bias_changed {
            if let Some(node) = snarl.get_node_mut(node_id) {
                if pts_changed {
                    new_biases.resize(new_points.len().saturating_sub(1), 0.0);
                    let json: Vec<Value> = new_points.iter().map(|p| serde_json::json!([p[0], p[1]])).collect();
                    node.params.insert("points".into(), Value::Array(json));
                }
                let bj: Vec<Value> = new_biases.iter()
                    .filter_map(|&b| Number::from_f64(b as f64).map(Value::Number))
                    .collect();
                node.params.insert("biases".into(), Value::Array(bj));
            }
        }

        // ── Controls below graph ──────────────────────────────────────────────
        let mut i0       = in_min;
        let mut i1       = in_max;
        let mut o0       = out_min;
        let mut o1       = out_max;
        let mut gx_f     = grid_x as f64;
        let mut gy_f     = grid_y as f64;
        let mut abs      = absolute;
        let mut snap_on  = snap;
        let mut sc_t     = scale_t;
        let mut tm       = trail_ms;
        let mut changed  = false;

        // The settings, in the family's rows (`curve_rows`).
        let abs_now = abs;
        let mut range_v = [i0, i1, o0, o1];
        let (rows_changed, rows) = super::curve_rows::curve_settings(
            ui,
            node_id,
            snarl,
            surface.size.x,
            super::curve_rows::CurveSettings {
                sc_t: &mut sc_t,
                abs: Some((&mut abs, true)),
                vec: None,
                snap: &mut snap_on,
                range: match view.unit {
                    Some(unit) => super::curve_rows::CurveRange::Motion { unit, abs: abs_now },
                    None => super::curve_rows::CurveRange::Full { v: &mut range_v, abs: abs_now },
                },
                gx: &mut gx_f,
                gy: &mut gy_f,
                grid_max: 20.0,
                trail: &mut tm,
                parts: super::curve_rows::CurveParts::ALL,
            },
        );
        changed |= rows_changed;
        [i0, i1, o0, o1] = range_v;
        super::curve_rows::publish_curve_rows_in_widget(ui, node_id, &rows, false);
        register_exposable_element(ui, node_id, "scale_row", rows.scale);
        register_exposable_element(ui, node_id, "range_row", rows.range);
        register_exposable_element(ui, node_id, "grid_row", rows.grid);
        surface.need(rows.min_w);

        if changed {
            if let Some(node) = snarl.get_node_mut(node_id) {
                for (k, v) in [
                    ("in_min", i0 as f64), ("in_max", i1 as f64),
                    ("out_min", o0 as f64), ("out_max", o1 as f64),
                ] {
                    if let Some(n) = Number::from_f64(v) { node.params.insert(k.into(), Value::Number(n)); }
                }
                node.params.insert("absolute".into(), Value::Bool(abs));
                node.params.insert("grid_x".into(),   serde_json::json!(gx_f as i64));
                node.params.insert("grid_y".into(),   serde_json::json!(gy_f as i64));
                node.params.insert("snap".into(),     Value::Bool(snap_on));
                super::curve_rows::set_curve_scale(node, sc_t);
                node.params.insert("trail_ms".into(),          serde_json::json!(tm));
            }
        }

        // Channels are added and dropped from the header's stepper.
        surface.end(ui);
    });
    if let Some(rect) = curve_graph_rect {
        register_exposable_element(ui, node_id, "curve", rect);
    }
    false
}

pub(crate) fn show_vec_response_curve_body(
    node_id: NodeId,
    _inputs: &[InPin],
    _outputs: &[OutPin],
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    body_w: f32,
    body_h: f32,
) -> bool {
    // ── Initialise params on first use ────────────────────────────────────────
    let needs_init = snarl.get_node(node_id).map(|n| !n.params.contains_key("points")).unwrap_or(false);
    if needs_init {
        if let Some(node) = snarl.get_node_mut(node_id) {
            node.params.insert("points".into(),   serde_json::json!([[0.0, 0.0], [1.0, 1.0]]));
            node.params.insert("biases".into(),   serde_json::json!([0.0]));
            node.params.insert("in_max".into(),   serde_json::json!(1.0f64));
            node.params.insert("out_max".into(),  serde_json::json!(1.0f64));
            node.params.insert("grid_x".into(),   serde_json::json!(4i64));
            node.params.insert("grid_y".into(),   serde_json::json!(4i64));
            node.params.insert("snap".into(),     Value::Bool(false));
            node.params.insert("scale_t".into(),  serde_json::json!(0.0f64));
            node.params.insert("trail_ms".into(), serde_json::json!(300i64));
        }
    }

    // ── Read params ───────────────────────────────────────────────────────────
    let (points, biases, in_max, out_max, grid_x, grid_y, snap, scale_t, trail_ms, show_scaled_grid, show_grid_labels) = snarl
        .get_node(node_id)
        .map(|n| {
            let pts: Vec<[f32; 2]> = n.params.get("points")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|p| {
                    let a = p.as_array()?;
                    Some([a.get(0)?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
                }).collect())
                .unwrap_or_else(|| vec![[0.0, 0.0], [1.0, 1.0]]);
            let bss: Vec<f32> = n.params.get("biases")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|b| b.as_f64().map(|f| f as f32)).collect())
                .unwrap_or_default();
            let i1  = n.params.get("in_max") .and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
            let o1  = n.params.get("out_max").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
            let gx  = n.params.get("grid_x").and_then(|v| v.as_i64()).unwrap_or(4).max(1) as usize;
            let gy  = n.params.get("grid_y").and_then(|v| v.as_i64()).unwrap_or(4).max(1) as usize;
            let sn  = n.params.get("snap").and_then(|v| v.as_bool()).unwrap_or(false);
            let sc  = n.params.get("scale_t").and_then(|v| v.as_f64()).map(|f| f as f32).unwrap_or(0.0);
            let tm  = n.params.get("trail_ms").and_then(|v| v.as_i64()).unwrap_or(300).clamp(0, TRAIL_MS_MAX);
            let ssg = n.params.get("show_scaled_grid").and_then(|v| v.as_bool()).unwrap_or(false);
            let sgl = n.params.get("show_grid_labels").and_then(|v| v.as_bool()).unwrap_or(MotionUnit::of(n).is_some());
            (pts, bss, i1, o1, gx, gy, sn, sc, tm, ssg, sgl)
        })
        .unwrap_or_else(|| (vec![[0.0, 0.0], [1.0, 1.0]], vec![], 1.0, 1.0, 4, 4, false, 0.0f32, 300, false, false));

    let n_channels = snarl.get_node(node_id).map(curve_channels).unwrap_or(1);
    // sig_f32 returns v.length() for Vec2, giving deflection magnitude
    let live_inputs: Vec<Option<f32>> = (0..n_channels)
        .map(|ch| snarl.get_node(node_id)
            .and_then(|n| n.extra.last_signals.get(ch)?.as_ref())
            .map(sig_f32))
        .collect();

    // Vec curve always operates in magnitude space; a gyro-fed one shows only
    // its view of the sensor (see `CurveView`).
    let view = CurveView::resolve(snarl.get_node(node_id), true, scale_t, [0.0, in_max, 0.0, out_max]);
    let (x_lo, x_hi) = (view.x_lo, view.x_hi);
    let (y_lo, y_hi) = (view.y_lo, view.y_hi);
    let x_range = x_hi - x_lo;
    let y_range = y_hi - y_lo;

    let mut new_points  = points.clone();
    let mut new_biases  = biases.clone();
    let mut pts_changed  = false;
    let mut bias_changed = false;
    let mut curve_graph_rect: Option<egui::Rect> = None;

    ui.vertical(|ui| {
        // The graph is what the module's corner grip sizes (`kit::Surface`): it had a grip
        // of its own in its corner, and a size kept in egui's memory rather than the patch.
        let mut surface = super::kit::Surface::begin(ui, node_id, body_w, body_h, egui::vec2(120.0, 100.0));
        // ── Graph ─────────────────────────────────────────────────────────────
        ui.allocate_ui(surface.size, |ui| {
                let (rect, bg_resp) =
                    ui.allocate_exact_size(ui.available_size(), egui::Sense::click());
                curve_graph_rect = Some(rect);
                let painter = ui.painter_at(rect);

                let c2s = |x: f32, y: f32| egui::pos2(
                    rect.left() + (x - x_lo) / x_range * rect.width(),
                    rect.bottom() - (y - y_lo) / y_range * rect.height(),
                );
                let s2c = |pos: egui::Pos2| -> [f32; 2] {[
                    x_lo + (pos.x - rect.left()) / rect.width() * x_range,
                    y_lo + (rect.bottom() - pos.y) / rect.height() * y_range,
                ]};
                // Vec curve is always one-sided [0,1] magnitude space; no bidirectional case.
                let redistribute_v = |mut nodes: Vec<f32>, n: usize| -> Vec<f32> {
                    let min_gap = 1.0f32 / n as f32 * 0.5;
                    for _ in 0..n {
                        nodes.sort_by(|a, b| a.partial_cmp(b).unwrap());
                        let crowded = (1..nodes.len().saturating_sub(1))
                            .filter(|&i| (nodes[i]-nodes[i-1]).min(nodes[i+1]-nodes[i]) < min_gap)
                            .min_by(|&a, &b| {
                                let ga = (nodes[a]-nodes[a-1]).min(nodes[a+1]-nodes[a]);
                                let gb = (nodes[b]-nodes[b-1]).min(nodes[b+1]-nodes[b]);
                                ga.partial_cmp(&gb).unwrap()
                            });
                        let Some(ci) = crowded else { break; };
                        nodes.remove(ci);
                        let (li, _) = nodes.windows(2).enumerate()
                            .max_by(|(_, a), (_, b)| (a[1]-a[0]).partial_cmp(&(b[1]-b[0])).unwrap())
                            .unwrap();
                        nodes.insert(li + 1, (nodes[li] + nodes[li+1]) * 0.5);
                    }
                    nodes.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    nodes
                };
                let scaled_grid_positions_v = |n: usize| -> Vec<f32> {
                    if n == 0 { return vec![0.0, 1.0]; }
                    if !show_scaled_grid {
                        return (0..=n).map(|i| i as f32 / n as f32).collect();
                    }
                    let nodes = (0..=n).map(|i| {
                        let t = i as f32 / n as f32;
                        1.0 - curve_scale_inv(1.0 - t, scale_t)
                    }).collect();
                    redistribute_v(nodes, n)
                };
                let snap_nodes_x = scaled_grid_positions_v(grid_x);
                let snap_nodes_y = scaled_grid_positions_v(grid_y);

                let do_snap = |x: f32, y: f32| -> (f32, f32) {
                    if !snap { return (x, y); }
                    let u = ((x - x_lo) / x_range).clamp(0.0, 1.0);
                    let v = ((y - y_lo) / y_range).clamp(0.0, 1.0);
                    let snap_u = snap_nodes_x.iter().copied()
                        .min_by(|a, b| (a - u).abs().partial_cmp(&(b - u).abs()).unwrap())
                        .unwrap_or(u);
                    let snap_v = snap_nodes_y.iter().copied()
                        .min_by(|a, b| (a - v).abs().partial_cmp(&(b - v).abs()).unwrap())
                        .unwrap_or(v);
                    snap_point(x, y, (x_lo + snap_u * x_range, y_lo + snap_v * y_range),
                        &snap_nodes_x, &snap_nodes_y, (x_lo, x_range, y_lo, y_range), true)
                };
                publish_nav_curve_snap(ui.ctx(), node_id, snap, &snap_nodes_x, &snap_nodes_y, (x_lo, x_range, y_lo, y_range), true);
                // Gamepad nav, as the plain curve body has it: where the graph is on the
                // screen (for the cursor's adds and deletes), and the dot it has selected.
                // Without them a stick's AutoMap curve - this body - showed the pad nothing
                // and took no add or delete, while a gyro's, the plain body, did.
                {
                    let pass = ui.ctx().cumulative_pass_nr();
                    let to_global = ui.ctx().layer_transform_to_global(ui.layer_id())
                        .unwrap_or(egui::emath::TSTransform::IDENTITY);
                    crate::canvas::viewer::publish_nav_curve_geom(ui.ctx(), node_id.0, (pass, to_global * rect, x_lo, x_hi, y_lo, y_hi));
                }
                let nav_sel: Option<(u64, usize, bool)> = ui.ctx()
                    .data(|d| d.get_temp(egui::Id::new(("gp_nav_curve_sel", node_id.0))));
                let nav_sel_dot: Option<usize> = nav_sel
                    .filter(|(p, _, _)| crate::widgets::nav_pass_matches(ui.ctx(), *p))
                    .map(|(_, i, _)| i);

                painter.rect_filled(rect, 2.0, crate::settings::tinted(GRAPH_BG_DEFAULT));

                let grid_x_positions: Vec<f32> = (1..grid_x).map(|i| x_lo + snap_nodes_x[i] * x_range).collect();
                let grid_y_positions: Vec<f32> = (1..grid_y).map(|i| y_lo + snap_nodes_y[i] * y_range).collect();

                let (grid_faint, grid_axis) = graph_grid_colors(None);
                let gs = egui::Stroke::new(0.5_f32, grid_faint);
                let gs = if curve_grid_shown(snarl, node_id, None) { gs } else { egui::Stroke::NONE };
                for &x in &grid_x_positions {
                    painter.line_segment([c2s(x, y_lo), c2s(x, y_hi)], gs);
                }
                for &y in &grid_y_positions {
                    painter.line_segment([c2s(x_lo, y), c2s(x_hi, y)], gs);
                }
                if let Some((a, b)) = identity_span(x_lo, x_hi, y_lo, y_hi) { painter.line_segment([c2s(a, a), c2s(b, b)], egui::Stroke::new(0.5_f32, grid_axis)); }

                if show_grid_labels {
                    let xs = grid_x_positions.iter().map(|&x| c2s(x, y_hi).x).zip(view.labels_in(&grid_x_positions));
                    let ys = grid_y_positions.iter().map(|&y| c2s(x_lo, y).y).zip(view.labels_out(&grid_y_positions));
                    paint_axis_labels(&painter, rect, xs.collect(), ys.collect());
                }

                if new_points.len() >= 2 {
                    let steps = 120usize;
                    let curve_pts: Vec<egui::Pos2> = (0..=steps)
                        .map(|i| {
                            let x = x_lo + x_range * i as f32 / steps as f32;
                            let y = sample_curve(&new_points, x, &new_biases).clamp(y_lo, y_hi);
                            c2s(x, y)
                        })
                        .collect();
                    for w in curve_pts.windows(2) {
                        painter.line_segment([w[0], w[1]],
                            egui::Stroke::new(1.5_f32, crate::settings::tinted_gray(200)));
                    }
                }
                // A layer on screen changing the curve: its curve over this one, in its
                // colour, so the difference shows.
                if let Some((lp, lb, color)) = crate::layers::curve_tint(ui.ctx(), node_id.0, &new_points, &new_biases) {
                    let steps = 120usize;
                    let pts: Vec<egui::Pos2> = (0..=steps)
                        .map(|i| {
                            let x = x_lo + x_range * i as f32 / steps as f32;
                            c2s(x, sample_curve(&lp, x, &lb).clamp(y_lo, y_hi))
                        })
                        .collect();
                    painter.add(egui::Shape::line(pts, egui::Stroke::new(2.0_f32, color)));
                }

                // Bias handles show on mouse Alt OR when the gamepad driver is in bias mode
                // this frame (hold-North in CurveDot level).
                let nav_bias = ui.ctx().data(|d|
                    d.get_temp::<u64>(egui::Id::new(("gp_nav_curve_bias", node_id.0))))
                    .map_or(false, |p| crate::widgets::nav_pass_matches(ui.ctx(), p));
                let alt_held = ui.input(|i| i.modifiers.alt) || nav_bias;
                let mut bends = crate::touch::BendFingers::begin(ui, ui.id().with(("bends", node_id)));
                if (alt_held || bends.exposed()) && new_points.len() >= 2 {
                    while new_biases.len() < new_points.len() - 1 { new_biases.push(0.0); }
                    for seg in 0..(new_points.len() - 1) {
                        let mid_x = (new_points[seg][0] + new_points[seg + 1][0]) * 0.5;
                        let mid_y = sample_curve(&new_points, mid_x, &new_biases).clamp(y_lo, y_hi);
                        let hpos  = c2s(mid_x, mid_y);
                        // A zoomed graph (a motion pick's view) leaves points outside it: no
                        // hidden handle may catch clicks meant for whatever is drawn there.
                        if !rect.expand(8.0).contains(hpos) { continue; }
                        let hid   = ui.id().with(("vbias_h", node_id, seg));
                        let hresp = ui.interact(
                            egui::Rect::from_center_size(hpos, egui::Vec2::splat(14.0)),
                            hid, egui::Sense::click_and_drag());
                        let finger = bends.finger(ui, hresp.id, hpos);
                        if hresp.double_clicked() {
                            new_biases[seg] = 0.0;
                            bias_changed = true;
                        } else if hresp.dragged() || finger.is_some() {
                            let dy = -(hresp.drag_delta().y + finger.unwrap_or(0.0)) / rect.height() * y_range;
                            new_biases[seg] = (new_biases[seg] + dy).clamp(-2.0, 2.0);
                            bias_changed = true;
                        }
                        let hcol = if hresp.hovered() || hresp.dragged() || finger.is_some() {
                            Color32::from_rgb(255, 220, 50)
                        } else { Color32::from_rgb(180, 140, 20) };
                        painter.circle_filled(hpos, bends.dot_radius(4.0), hcol);
                        painter.circle_stroke(hpos, bends.dot_radius(4.0),
                            egui::Stroke::new(1.0_f32, crate::settings::tinted_gray(100)));
                    }
                }

                let mut remove_idx: Option<usize> = None;
                let mut point_down = false;
                for i in 0..new_points.len() {
                    let [px, py] = new_points[i];
                    let screen   = c2s(px, py);
                    // A zoomed graph (a motion pick's view) leaves points outside it: no
                    // hidden handle may catch clicks meant for whatever is drawn there.
                    if !rect.expand(8.0).contains(screen) { continue; }
                    let pt_id    = ui.id().with(("vcpt", node_id, i));
                    let pt_resp  = ui.interact(
                        egui::Rect::from_center_size(screen, egui::Vec2::splat(12.0)),
                        pt_id, egui::Sense::click_and_drag());
                    point_down |= pt_resp.is_pointer_button_down_on() || pt_resp.dragged();

                    let origin_id = ui.id().with(("vcrv_pt_origin_inline", node_id, i));
                    if pt_resp.drag_started() && !alt_held {
                        ui.ctx().data_mut(|d| d.insert_temp(origin_id, [px, py, 0.0f32, 0.0f32]));
                    }
                    if pt_resp.dragged() && !alt_held {
                        let prev = ui.ctx().data(|d| d.get_temp::<[f32;4]>(origin_id))
                            .unwrap_or([px, py, 0.0, 0.0]);
                        let dd  = pt_resp.drag_delta();
                        let acc_x_px = prev[2] + dd.x;
                        let acc_y_px = prev[3] + dd.y;
                        ui.ctx().data_mut(|d| d.insert_temp(origin_id, [prev[0], prev[1], acc_x_px, acc_y_px]));
                        let nx_raw = prev[0] + acc_x_px * x_range / rect.width();
                        let ny_raw = prev[1] - acc_y_px * y_range / rect.height();
                        let lo_x   = new_points.get(i.wrapping_sub(1)).map(|p| p[0] + 0.001).unwrap_or(x_lo);
                        let hi_x   = new_points.get(i + 1).map(|p| p[0] - 0.001).unwrap_or(x_hi);
                        let (sx, sy) = do_snap(nx_raw, ny_raw);
                        new_points[i] = [sx.clamp(lo_x, hi_x), sy.clamp(y_lo, y_hi)];
                        pts_changed = true;
                    }
                    if pt_resp.drag_stopped() {
                        ui.ctx().data_mut(|d| d.remove_temp::<[f32;4]>(origin_id));
                    }
                    // Double-click: onto the 1:1 line — output equal to its input.
                    if pt_resp.double_clicked() {
                        new_points[i][1] = new_points[i][0].clamp(0.0, 1.0);
                        pts_changed = true;
                    }
                    if new_points.len() > 2 { bends.removal_ring(ui, &pt_resp, screen); }
                    if pt_resp.secondary_clicked() && !bends.keeps_point(ui, &pt_resp) && new_points.len() > 2 {
                        remove_idx = Some(i);
                        pts_changed = true;
                    }
                    // Gamepad-nav selected dot: accent glow ring so the user can see which
                    // point is targeted for move/delete.
                    if nav_sel_dot == Some(i) {
                        let accent = ui.visuals().selection.stroke.color;
                        let [r, g, b, _] = accent.to_array();
                        for k in 1..=4 {
                            let rad = 6.0 + k as f32 * 2.5;
                            let a = (120.0 * (1.0 - k as f32 / 5.0)) as u8;
                            painter.circle_stroke(screen, rad,
                                egui::Stroke::new(2.0_f32, Color32::from_rgba_unmultiplied(r, g, b, a)));
                        }
                        painter.circle_stroke(screen, 7.0, egui::Stroke::new(2.0_f32, accent));
                    }
                    let nav_here = nav_sel_dot == Some(i);
                    let col = if pt_resp.hovered() || pt_resp.dragged() || nav_here { Color32::WHITE } else { crate::settings::tinted_gray(190) };
                    painter.circle_filled(screen, 5.0, col);
                    painter.circle_stroke(screen, 5.0, egui::Stroke::new(1.0_f32, crate::settings::tinted_gray(80)));
                    // The dot's output value: always with the grid labels, else while handled.
                    if show_grid_labels || pt_resp.hovered() || pt_resp.dragged() {
                        paint_point_value(&painter, rect, screen, view.value_out(py));
                    }
                }

                bends.finish(ui, point_down);
                if let Some(idx) = remove_idx { curve_remove_point(&mut new_points, &mut new_biases, idx); }
                if bg_resp.double_clicked() {
                    if let Some(pos) = bg_resp.interact_pointer_pos() {
                        let [gx_raw, gy_raw] = s2c(pos);
                        let (gx_sn, gy_sn)   = do_snap(gx_raw, gy_raw);
                        let gx = gx_sn.clamp(x_lo, x_hi);
                        let gy = gy_sn.clamp(y_lo, y_hi);
                        let idx = new_points.partition_point(|p| p[0] < gx);
                        curve_insert_point(&mut new_points, &mut new_biases, idx, [gx, gy]);
                        pts_changed = true;
                    }
                }

                // Live-position trails (magnitude of Vec2 input → position on curve).
                // With a layer morphing the shape, the dot and its trail ride that
                // morphing curve - the coloured line drawn above - not the patch's own.
                let live = crate::layers::curve_tint(ui.ctx(), node_id.0, &new_points, &new_biases);
                let (lpt, lbi) = match &live {
                    Some((p, b, _)) => (p.as_slice(), b.as_slice()),
                    None => (new_points.as_slice(), new_biases.as_slice()),
                };
                let abs_max   = view.in_max.abs().max(f32::EPSILON);
                let trail_dur = std::time::Duration::from_millis(trail_ms as u64);
                let now       = std::time::Instant::now();
                let mut has_active = false;
                for (ch, raw_opt) in live_inputs.iter().enumerate() {
                    let Some(raw) = raw_opt else { continue; };
                    has_active = true;
                    let graph_x = curve_scale((raw.abs() / abs_max).clamp(0.0, 1.0), scale_t);
                    type Trail = std::collections::VecDeque<(f32, std::time::Instant)>;
                    let trail_id = ui.id().with(("vtrail", node_id, ch as u32));
                    let mut trail: Trail = ui.data(|d| d.get_temp::<Trail>(trail_id).clone().unwrap_or_default());
                    if trail_ms > 0 {
                        push_trail_sample(&mut trail, graph_x, now, trail_dur);
                        while trail.front().map(|&(_, t)| now.duration_since(t) > trail_dur).unwrap_or(false) {
                            trail.pop_front();
                        }
                    } else { trail.clear(); }
                    let trail_pts: Vec<(f32, std::time::Instant)> = trail.iter().cloned().collect();
                    ui.data_mut(|d| d.insert_temp(trail_id, trail));
                    let ch_col = MULTI_COLORS[ch % MULTI_COLORS.len()];
                    for w in trail_pts.windows(2) {
                        let (x0, _)  = w[0];
                        let (x1, t1) = w[1];
                        let age   = now.duration_since(t1).as_secs_f32() / trail_dur.as_secs_f32();
                        let alpha = ((1.0 - age.clamp(0.0, 1.0)) * 220.0) as u8;
                        let col   = Color32::from_rgba_unmultiplied(ch_col.r(), ch_col.g(), ch_col.b(), alpha);
                        let steps = (((x1 - x0).abs() / x_range * 80.0) as usize).max(1);
                        let x0_y  = sample_curve(lpt, x0, lbi).clamp(y_lo, y_hi);
                        let mut prev = c2s(x0, x0_y);
                        for s in 1..=steps {
                            let t  = s as f32 / steps as f32;
                            let ix = x0 + (x1 - x0) * t;
                            let iy = sample_curve(lpt, ix, lbi).clamp(y_lo, y_hi);
                            let next = c2s(ix, iy);
                            painter.line_segment([prev, next], egui::Stroke::new(1.5_f32, col));
                            prev = next;
                        }
                    }
                    let graph_y = sample_curve(lpt, graph_x, lbi).clamp(y_lo, y_hi);
                    let head_col = Color32::from_rgba_unmultiplied(ch_col.r(), ch_col.g(), ch_col.b(), 220);
                    painter.circle_filled(c2s(graph_x, graph_y), 3.5, head_col);
                }
                if has_active { request_repaint_throttled(ui.ctx()); }
                // Live reading at the mouse or gamepad cursor, with the labels.
                if show_grid_labels && !ui.input(|i| i.pointer.any_down()) {
                    if let Some(at) = graph_reading_pos(ui, rect, bg_resp.hover_pos()) {
                        paint_cursor_reading(&painter, rect, at, (x_lo, x_hi, y_lo, y_hi),
                            |x| sample_curve(lpt, x, lbi),
                            |gx, gy| format!("{}  →  {}", view.value_in(gx), view.value_out(gy)));
                    }
                }

                // Right-click on empty graph → save/load/copy/paste/reset
                // (shared with the header buttons; uses .fxc format).
                let mut menu_mutated = false;
                crate::touch::context_menu(&bg_resp, |ui| {
                    if curve_context_menu(ui, node_id, snarl, None) {
                        menu_mutated = true;
                    }
                });
                if menu_mutated {
                    if let Some(node) = snarl.get_node(node_id) {
                        let (pk, bk) = curve_param_keys(node);
                        new_points = node.params.get(pk).and_then(|v| v.as_array())
                            .map(|arr| arr.iter().filter_map(|p| {
                                let a = p.as_array()?;
                                Some([a.get(0)?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
                            }).collect())
                            .unwrap_or_else(|| vec![[0.0, 0.0], [1.0, 1.0]]);
                        new_biases = node.params.get(bk).and_then(|v| v.as_array())
                            .map(|arr| arr.iter().filter_map(|b| b.as_f64().map(|f| f as f32)).collect())
                            .unwrap_or_default();
                    }
                    pts_changed = false;
                    bias_changed = false;
                }
            });

        // ── Write back curve points / biases ──────────────────────────────────
        if pts_changed || bias_changed {
            if let Some(node) = snarl.get_node_mut(node_id) {
                if pts_changed {
                    new_biases.resize(new_points.len().saturating_sub(1), 0.0);
                    let json: Vec<Value> = new_points.iter().map(|p| serde_json::json!([p[0], p[1]])).collect();
                    node.params.insert("points".into(), Value::Array(json));
                }
                let bj: Vec<Value> = new_biases.iter()
                    .filter_map(|&b| Number::from_f64(b as f64).map(Value::Number))
                    .collect();
                node.params.insert("biases".into(), Value::Array(bj));
            }
        }

        // ── Controls below graph ──────────────────────────────────────────────
        let mut i1      = in_max;
        let mut o1      = out_max;
        let mut gx_f    = grid_x as f64;
        let mut gy_f    = grid_y as f64;
        let mut snap_on = snap;
        let mut sc_t    = scale_t;
        let mut tm      = trail_ms;
        let mut changed = false;

        // The settings, in the family's rows (`curve_rows`).
        let (rows_changed, rows) = super::curve_rows::curve_settings(
            ui,
            node_id,
            snarl,
            surface.size.x,
            super::curve_rows::CurveSettings {
                sc_t: &mut sc_t,
                abs: None,
                vec: None,
                snap: &mut snap_on,
                range: match view.unit {
                    Some(unit) => super::curve_rows::CurveRange::Motion { unit, abs: true },
                    None => super::curve_rows::CurveRange::Max { i1: &mut i1, o1: &mut o1, floor: 0.001 },
                },
                gx: &mut gx_f,
                gy: &mut gy_f,
                grid_max: 20.0,
                trail: &mut tm,
                parts: super::curve_rows::CurveParts::ALL,
            },
        );
        changed |= rows_changed;
        super::curve_rows::publish_curve_rows_in_widget(ui, node_id, &rows, true);
        register_exposable_element(ui, node_id, "scale_row", rows.scale);
        register_exposable_element(ui, node_id, "range_row", rows.range);
        register_exposable_element(ui, node_id, "grid_row", rows.grid);
        surface.need(rows.min_w);

        if changed {
            if let Some(node) = snarl.get_node_mut(node_id) {
                if let Some(n) = Number::from_f64(i1 as f64)   { node.params.insert("in_max".into(),  Value::Number(n)); }
                if let Some(n) = Number::from_f64(o1 as f64)   { node.params.insert("out_max".into(), Value::Number(n)); }
                super::curve_rows::set_curve_scale(node, sc_t);
                node.params.insert("grid_x".into(),            serde_json::json!(gx_f as i64));
                node.params.insert("grid_y".into(),            serde_json::json!(gy_f as i64));
                node.params.insert("snap".into(),              Value::Bool(snap_on));
                node.params.insert("trail_ms".into(),          serde_json::json!(tm));
            }
        }

        // Channels are added and dropped from the header's stepper.
        surface.end(ui);
    });
    if let Some(rect) = curve_graph_rect {
        register_exposable_element(ui, node_id, "curve", rect);
    }
    false
}

// ── Two-way Response Curve body ───────────────────────────────────────────────

#[allow(clippy::too_many_lines)]
pub(crate) fn show_twoway_response_curve_body(
    node_id: NodeId,
    _inputs: &[InPin],
    _outputs: &[OutPin],
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    body_w: f32,
    body_h: f32,
) -> bool {
    let automap = snarl.get_node(node_id).is_some_and(|n| is_automap_curve(&n.module_id));
    // No vsync bypass — same rationale as show_response_curve_body.
    let needs_init = snarl.get_node(node_id).map(|n| !n.params.contains_key("points")).unwrap_or(false);
    if needs_init {
        if let Some(node) = snarl.get_node_mut(node_id) {
            node.params.insert("points".into(),    serde_json::json!([[0.0, 0.0], [1.0, 1.0]]));
            node.params.insert("biases".into(),    serde_json::json!([0.0]));
            node.params.insert("points_dn".into(), serde_json::json!([[0.0, 0.0], [1.0, 1.0]]));
            node.params.insert("biases_dn".into(), serde_json::json!([0.0]));
            node.params.insert("absolute".into(),  Value::Bool(true));
            node.params.insert("in_min".into(),    serde_json::json!(-1.0));
            node.params.insert("in_max".into(),    serde_json::json!( 1.0));
            node.params.insert("out_min".into(),   serde_json::json!(-1.0));
            node.params.insert("out_max".into(),   serde_json::json!( 1.0));
            node.params.insert("grid_x".into(),    serde_json::json!(4i64));
            node.params.insert("grid_y".into(),    serde_json::json!(4i64));
            node.params.insert("snap".into(),      Value::Bool(false));
            node.params.insert("scale_t".into(),   serde_json::json!(0.0f64));
            node.params.insert("trail_ms".into(),  serde_json::json!(300i64));
            node.params.insert("active_lane".into(), Value::String("up".into()));
            node.params.insert("vec_mode".into(),    Value::Bool(false));
            node.params.insert("hysteresis_pct".into(), serde_json::json!(0.5f64));
            node.params.insert("interp_ms".into(),      serde_json::json!(50.0f64));
        }
    }

    let node_data = match snarl.get_node(node_id).cloned() { Some(n) => n, None => return false };

    let read_pts = |key: &str| -> Vec<[f32; 2]> {
        node_data.params.get(key).and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|p| {
                let a = p.as_array()?;
                Some([a.get(0)?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
            }).collect())
            .unwrap_or_else(|| vec![[0.0, 0.0], [1.0, 1.0]])
    };
    let read_biases = |key: &str| -> Vec<f32> {
        node_data.params.get(key).and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|b| b.as_f64().map(|f| f as f32)).collect())
            .unwrap_or_default()
    };

    let pts_up    = read_pts("points");
    let biases_up = read_biases("biases");
    let pts_dn    = read_pts("points_dn");
    let biases_dn = read_biases("biases_dn");

    let absolute  = node_data.params.get("absolute").and_then(|v| v.as_bool()).unwrap_or(true);
    let in_min    = node_data.params.get("in_min") .and_then(|v| v.as_f64()).unwrap_or(-1.0) as f32;
    let in_max    = node_data.params.get("in_max") .and_then(|v| v.as_f64()).unwrap_or( 1.0) as f32;
    let out_min   = node_data.params.get("out_min").and_then(|v| v.as_f64()).unwrap_or(-1.0) as f32;
    let out_max   = node_data.params.get("out_max").and_then(|v| v.as_f64()).unwrap_or( 1.0) as f32;
    let grid_x    = node_data.params.get("grid_x").and_then(|v| v.as_i64()).unwrap_or(4).max(1) as usize;
    let grid_y    = node_data.params.get("grid_y").and_then(|v| v.as_i64()).unwrap_or(4).max(1) as usize;
    let snap      = node_data.params.get("snap").and_then(|v| v.as_bool()).unwrap_or(false);
    let scale_t   = node_data.params.get("scale_t").and_then(|v| v.as_f64()).map(|f| f as f32).unwrap_or(0.0);
    let trail_ms  = node_data.params.get("trail_ms").and_then(|v| v.as_i64()).unwrap_or(300).clamp(0, TRAIL_MS_MAX);
    let active_lane = node_data.params.get("active_lane").and_then(|v| v.as_str()).unwrap_or("up").to_string();
    let vec_mode  = twoway_vec_mode(&node_data);
    let hyst_pct  = node_data.params.get("hysteresis_pct").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;
    let interp_ms = node_data.params.get("interp_ms")     .and_then(|v| v.as_f64()).unwrap_or(50.0) as f32;
    let show_scaled_grid = node_data.params.get("show_scaled_grid").and_then(|v| v.as_bool()).unwrap_or(false);
    let show_grid_labels = node_data.params.get("show_grid_labels").and_then(|v| v.as_bool()).unwrap_or(MotionUnit::of(&node_data).is_some());

    let legend = curve_channel_labels(&node_data);

    let absolute_eff = absolute || vec_mode;
    // A motion pick runs on the whole sensor and shows only its view of it.
    let view = CurveView::resolve(Some(&node_data), absolute_eff, scale_t, [in_min, in_max, out_min, out_max]);
    let (x_lo, x_hi) = (view.x_lo, view.x_hi);
    // The Hyst graph's Y is a band width, 0..TWOWAY_HYST_MAX_PCT, in any mode.
    let hyst_lane = active_lane == "hy";
    let (y_lo, y_hi) = if hyst_lane { (0.0, 1.0) } else { (view.y_lo, view.y_hi) };
    let x_range = x_hi - x_lo;
    let y_range = y_hi - y_lo;
    let lane_up  = active_lane == "up";
    let lane_ix: u8 = if lane_up { 0 } else if hyst_lane { 2 } else { 1 };

    let mut new_pts_up    = pts_up.clone();
    let mut new_biases_up = biases_up.clone();
    let mut new_pts_dn    = pts_dn.clone();
    let mut new_biases_dn = biases_dn.clone();
    let mut pts_up_changed  = false;
    let mut bias_up_changed = false;
    let mut pts_dn_changed  = false;
    let mut bias_dn_changed = false;
    let (pts_hy, biases_hy) = twoway_hyst_points(&node_data);
    let mut new_pts_hy    = pts_hy.clone();
    let mut new_biases_hy = biases_hy.clone();
    let mut pts_hy_changed  = false;
    let mut bias_hy_changed = false;
    let mut params_changed  = false;
    let mut undo_requested  = false;

    let mut gx_f    = grid_x;
    let mut gy_f    = grid_y;
    let mut snap_on = snap;
    let mut sc_t    = scale_t;
    let mut i1      = in_max;
    let mut o1      = out_max;
    let mut abs_on  = absolute;
    let mut vm      = vec_mode;
    let mut h_pct   = hyst_pct;
    let mut h_dir   = node_data.params.get("hyst_dir").and_then(|v| v.as_str()).unwrap_or("both").to_string();
    let mut h_start = node_data.params.get("hyst_start_up").and_then(|v| v.as_bool()).unwrap_or(false);
    let mut i_ms    = interp_ms;
    let mut ph_ms   = node_data.params.get("peak_hold_ms").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
    let mut ph_dir  = node_data.params.get("peak_hold_dir").and_then(|v| v.as_str()).unwrap_or("up").to_string();
    let mut tm      = trail_ms;
    let ssg     = show_scaled_grid;
    let sgl     = show_grid_labels;
    let mut lane_sel = active_lane.clone();
    let mut curve_graph_rect: Option<egui::Rect> = None;

    ui.vertical(|ui| {
        // The graph is what the module's corner grip sizes (`kit::Surface`): it had a grip
        // of its own in its corner, and a size kept in egui's memory rather than the patch.
        let mut surface = super::kit::Surface::begin(ui, node_id, body_w, body_h, egui::vec2(120.0, 100.0));
        // Which curve the graph edits: one joined pill, as the other modules' choices are.
        {
            surface.need(TW_LANE_W * super::simple_bodies::control_width_factor());
            let w = surface.size.x.max(TW_LANE_W);
            let cells = super::curve_rows::pill_bands(ui, w, &[TW_LANE_W]);
            let lanes = [
                ("up".to_string(), "↑ up", "Edit the rising-input curve"),
                ("dn".to_string(), "↓ down", "Edit the falling-input curve"),
                ("hy".to_string(), "hyst", HYST_GRAPH_TAB_HINT),
            ];
            if let Some(l) = super::curve_rows::segmented(ui, cells[0], &lane_sel, &lanes, ("tw_lane", node_id.0)) {
                lane_sel = l;
                params_changed = true;
            }
            register_exposable_element(ui, node_id, "lane_toggle", cells[0]);
        }

        ui.allocate_ui(surface.size, |ui| {
                // bg uses Sense::click only so child interact() calls can capture drags
                let (rect, bg_resp) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click());
                curve_graph_rect = Some(rect);

                let c2s = |x: f32, y: f32| egui::pos2(
                    rect.left() + (x - x_lo) / x_range * rect.width(),
                    rect.bottom() - (y - y_lo) / y_range * rect.height(),
                );
                let s2c = |pos: egui::Pos2| -> [f32; 2] {[
                    x_lo + (pos.x - rect.left()) / rect.width() * x_range,
                    y_lo + (rect.bottom() - pos.y) / rect.height() * y_range,
                ]};

                // Gamepad-nav: publish graph geometry (global/screen space) + read
                // the selected-dot index, same as the float/vec curve bodies.
                let pass = ui.ctx().cumulative_pass_nr();
                let to_global = ui.ctx().layer_transform_to_global(ui.layer_id())
                    .unwrap_or(egui::emath::TSTransform::IDENTITY);
                crate::canvas::viewer::publish_nav_curve_geom(ui.ctx(), node_id.0, (pass, to_global * rect, x_lo, x_hi, y_lo, y_hi));
                let nav_sel: Option<(u64, usize, bool)> = ui.ctx()
                    .data(|d| d.get_temp(egui::Id::new(("gp_nav_curve_sel", node_id.0))));
                let nav_sel_dot: Option<usize> = nav_sel
                    .filter(|(p, _, _)| crate::widgets::nav_pass_matches(ui.ctx(), *p))
                    .map(|(_, i, _)| i);
                let nav_editing_dot: bool = nav_sel.map(|(_, _, e)| e).unwrap_or(false);

                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 2.0, crate::settings::tinted(GRAPH_BG_DEFAULT));

                // Grid positions (same redistribute algorithm as float body)
                let redistribute = |mut nodes: Vec<f32>, n: usize| -> Vec<f32> {
                    let min_gap = 1.0f32 / n as f32 * 0.5;
                    for _ in 0..n {
                        nodes.sort_by(|a, b| a.partial_cmp(b).unwrap());
                        let crowded = (1..nodes.len().saturating_sub(1))
                            .filter(|&i| (nodes[i]-nodes[i-1]).min(nodes[i+1]-nodes[i]) < min_gap)
                            .min_by(|&a, &b| {
                                let ga = (nodes[a]-nodes[a-1]).min(nodes[a+1]-nodes[a]);
                                let gb = (nodes[b]-nodes[b-1]).min(nodes[b+1]-nodes[b]);
                                ga.partial_cmp(&gb).unwrap()
                            });
                        let Some(ci) = crowded else { break; };
                        nodes.remove(ci);
                        let (li, _) = nodes.windows(2).enumerate()
                            .max_by(|(_, a), (_, b)| (a[1]-a[0]).partial_cmp(&(b[1]-b[0])).unwrap()).unwrap();
                        nodes.insert(li + 1, (nodes[li] + nodes[li+1]) * 0.5);
                    }
                    nodes.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    nodes
                };
                let scaled_grid = |n: usize| -> Vec<f32> {
                    if n == 0 { return vec![0.0, 1.0]; }
                    if !ssg { return (0..=n).map(|i| i as f32 / n as f32).collect(); }
                    if absolute_eff {
                        redistribute((0..=n).map(|i| 1.0 - curve_scale_inv(1.0 - i as f32 / n as f32, sc_t)).collect(), n)
                    } else {
                        let hlo = n / 2; let hhi = n - hlo;
                        let lo: Vec<f32> = (0..=hlo).map(|i| 0.5 - (1.0 - curve_scale_inv(1.0 - i as f32 / hlo as f32, sc_t)) * 0.5).collect();
                        let hi: Vec<f32> = (0..=hhi).map(|i| 0.5 + (1.0 - curve_scale_inv(1.0 - i as f32 / hhi as f32, sc_t)) * 0.5).collect();
                        let mut m = redistribute(lo, hlo);
                        for v in redistribute(hi, hhi).iter().skip(1) { m.push(*v); }
                        m.sort_by(|a, b| a.partial_cmp(b).unwrap()); m
                    }
                };
                let sx = scaled_grid(gx_f);
                let sy = scaled_grid(gy_f);
                let do_snap = |x: f32, y: f32| -> (f32, f32) {
                    if !snap_on { return (x, y); }
                    let u = ((x-x_lo)/x_range).clamp(0.0, 1.0);
                    let v = ((y-y_lo)/y_range).clamp(0.0, 1.0);
                    let su = sx.iter().copied().min_by(|a, b| (a-u).abs().partial_cmp(&(b-u).abs()).unwrap()).unwrap_or(u);
                    let sv = sy.iter().copied().min_by(|a, b| (a-v).abs().partial_cmp(&(b-v).abs()).unwrap()).unwrap_or(v);
                    snap_point(x, y, (x_lo + su * x_range, y_lo + sv * y_range),
                        &sx, &sy, (x_lo, x_range, y_lo, y_range), !hyst_lane)
                };
                publish_nav_curve_snap(ui.ctx(), node_id, snap_on, &sx, &sy, (x_lo, x_range, y_lo, y_range), !hyst_lane);
                let gxp: Vec<f32> = (1..gx_f).map(|i| x_lo + sx[i] * x_range).collect();
                let gyp: Vec<f32> = (1..gy_f).map(|i| y_lo + sy[i] * y_range).collect();
                let (grid_faint, grid_axis) = graph_grid_colors(None);
                let gs = egui::Stroke::new(0.5_f32, grid_faint);
                let gs = if curve_grid_shown(snarl, node_id, None) { gs } else { egui::Stroke::NONE };
                for &x in &gxp { painter.line_segment([c2s(x, y_lo), c2s(x, y_hi)], gs); }
                for &y in &gyp { painter.line_segment([c2s(x_lo, y), c2s(x_hi, y)], gs); }
                if !hyst_lane { if let Some((a, b)) = identity_span(x_lo, x_hi, y_lo, y_hi) { painter.line_segment([c2s(a, a), c2s(b, b)], egui::Stroke::new(0.5_f32, grid_axis)); } }

                let mut label_inset = egui::Vec2::ZERO;
                if sgl {
                    let xl = view.labels_in(&gxp);
                    // The Hyst graph's Y is a band width, as a percentage.
                    let yl = if hyst_lane {
                        axis_labels(&gyp.iter().map(|&y| (y - y_lo) / y_range * TWOWAY_HYST_MAX_PCT).collect::<Vec<_>>(), "%")
                    } else {
                        view.labels_out(&gyp)
                    };
                    label_inset = paint_axis_labels(&painter, rect,
                        gxp.iter().map(|&x| c2s(x, y_hi).x).zip(xl).collect(),
                        gyp.iter().map(|&y| c2s(x_lo, y).y).zip(yl).collect());
                }

                // The lane not being edited, faint in its colour.
                let signal = MULTI_COLORS[0];
                for (inact_pts, inact_bias, up) in twoway_dim_curves(lane_up, hyst_lane, absolute_eff, (&pts_up, &biases_up), (&pts_dn, &biases_dn)) {
                    paint_twoway_lane(&painter, inact_pts, inact_bias, twoway_lane_color(signal, up), false, &c2s, (x_lo, x_hi, y_lo, y_hi));
                }

                // Active lane (solid gray, same as float body)
                let edit_pts_r = if hyst_lane { &pts_hy } else if lane_up { &pts_up } else { &pts_dn };
                let (new_edit_pts, new_edit_biases, pts_changed_ref, bias_changed_ref) = if hyst_lane {
                    (&mut new_pts_hy, &mut new_biases_hy, &mut pts_hy_changed, &mut bias_hy_changed)
                } else if lane_up {
                    (&mut new_pts_up, &mut new_biases_up, &mut pts_up_changed, &mut bias_up_changed)
                } else {
                    (&mut new_pts_dn, &mut new_biases_dn, &mut pts_dn_changed, &mut bias_dn_changed)
                };
                // The lane being edited in its colour, half see-through so the trail riding it
                // in the full colour stands out; the Hyst graph in grey (a one-dot one draws
                // as its flat band).
                if hyst_lane && !new_edit_pts.is_empty() {
                    let cp: Vec<egui::Pos2> = (0..=120).map(|i| { let x = x_lo + x_range * i as f32 / 120.0; c2s(x, sample_curve(new_edit_pts, x, new_edit_biases).clamp(y_lo, y_hi)) }).collect();
                    painter.add(egui::Shape::line(cp, egui::Stroke::new(1.5_f32, crate::settings::tinted_gray(200))));
                } else if !hyst_lane {
                    paint_twoway_lane(&painter, new_edit_pts, new_edit_biases, twoway_lane_color(signal, lane_up), true, &c2s, (x_lo, x_hi, y_lo, y_hi));
                }
                // A layer on screen changing either lane: its lane over this one, in its colour.
                crate::layers::paint_curve_overlays(ui.ctx(), &painter, node_id.0,
                    &[("points", "biases", &pts_up, &biases_up), ("points_dn", "biases_dn", &pts_dn, &biases_dn)],
                    |p, b| (0..=120).map(|i| { let x = x_lo + x_range * i as f32 / 120.0; c2s(x, sample_curve(p, x, b).clamp(y_lo, y_hi)) }).collect());

                // Alt-drag bias handles (mouse Alt OR gamepad bias mode).
                let nav_bias = ui.ctx().data(|d|
                    d.get_temp::<u64>(egui::Id::new(("gp_nav_curve_bias", node_id.0))))
                    .map_or(false, |p| crate::widgets::nav_pass_matches(ui.ctx(), p));
                let alt_held = ui.input(|i| i.modifiers.alt) || nav_bias;
                let mut bends = crate::touch::BendFingers::begin(ui, ui.id().with(("bends", node_id)));
                if (alt_held || bends.exposed()) && new_edit_pts.len() >= 2 {
                    while new_edit_biases.len() < new_edit_pts.len() - 1 { new_edit_biases.push(0.0); }
                    for seg in 0..(new_edit_pts.len() - 1) {
                        let mid_x = (new_edit_pts[seg][0] + new_edit_pts[seg+1][0]) * 0.5;
                        let mid_y = sample_curve(new_edit_pts, mid_x, new_edit_biases).clamp(y_lo, y_hi);
                        let hpos  = c2s(mid_x, mid_y);
                        // A zoomed graph (a motion pick's view) leaves points outside it: no
                        // hidden handle may catch clicks meant for whatever is drawn there.
                        if !rect.expand(8.0).contains(hpos) { continue; }
                        let hresp = ui.interact(egui::Rect::from_center_size(hpos, egui::Vec2::splat(14.0)), ui.id().with(("twbh", node_id, lane_ix, seg as u32)), egui::Sense::click_and_drag());
                        let finger = bends.finger(ui, hresp.id, hpos);
                        if hresp.double_clicked() { new_edit_biases[seg] = 0.0; *bias_changed_ref = true; }
                        else if hresp.dragged() || finger.is_some() { let dy = -(hresp.drag_delta().y + finger.unwrap_or(0.0)) / rect.height() * y_range; new_edit_biases[seg] = (new_edit_biases[seg] + dy).clamp(-2.0, 2.0); *bias_changed_ref = true; }
                        let hcol = if hresp.hovered() || hresp.dragged() || finger.is_some() { Color32::from_rgb(255,220,50) } else { Color32::from_rgb(180,140,20) };
                        painter.circle_filled(hpos, bends.dot_radius(4.0), hcol);
                        painter.circle_stroke(hpos, bends.dot_radius(4.0), egui::Stroke::new(1.0_f32, crate::settings::tinted_gray(100)));
                    }
                }

                // Control point handles
                let mut remove_idx: Option<usize> = None;
                let mut point_down = false;
                for i in 0..edit_pts_r.len() {
                    let [px, py] = edit_pts_r[i];
                    let screen   = c2s(px, py);
                    // A zoomed graph (a motion pick's view) leaves points outside it: no
                    // hidden handle may catch clicks meant for whatever is drawn there.
                    if !rect.expand(8.0).contains(screen) { continue; }
                    let pt_id    = ui.id().with(("twpt", node_id, lane_ix, i as u32));
                    let pt_resp  = ui.interact(egui::Rect::from_center_size(screen, egui::Vec2::splat(12.0)), pt_id, egui::Sense::click_and_drag());
                    point_down |= pt_resp.is_pointer_button_down_on() || pt_resp.dragged();
                    let oid      = ui.id().with(("twpt_orig", node_id, lane_ix, i as u32));
                    if pt_resp.drag_started() && !alt_held { ui.ctx().data_mut(|d| d.insert_temp(oid, [px, py, 0.0f32, 0.0f32])); }
                    if pt_resp.dragged() && !alt_held {
                        let prev = ui.ctx().data(|d| d.get_temp::<[f32;4]>(oid)).unwrap_or([px, py, 0.0, 0.0]);
                        let dd = pt_resp.drag_delta();
                        let (ax, ay) = (prev[2]+dd.x, prev[3]+dd.y);
                        ui.ctx().data_mut(|d| d.insert_temp(oid, [prev[0], prev[1], ax, ay]));
                        let nx = prev[0] + ax * x_range / rect.width();
                        let ny = prev[1] - ay * y_range / rect.height();
                        let lox = new_edit_pts.get(i.wrapping_sub(1)).map(|p| p[0]+0.001).unwrap_or(x_lo);
                        let hix = new_edit_pts.get(i+1).map(|p| p[0]-0.001).unwrap_or(x_hi);
                        let (sx2, sy2) = do_snap(nx, ny);
                        new_edit_pts[i] = [sx2.clamp(lox, hix), sy2.clamp(y_lo, y_hi)];
                        *pts_changed_ref = true;
                    }
                    if pt_resp.drag_stopped() { ui.ctx().data_mut(|d| d.remove_temp::<[f32;4]>(oid)); }
                    // Double-click: onto the 1:1 line — output equal to its input.
                    if pt_resp.double_clicked() && !hyst_lane {
                        let lo = if absolute_eff { 0.0 } else { -1.0 };
                        new_edit_pts[i][1] = new_edit_pts[i][0].clamp(lo, 1.0);
                        *pts_changed_ref = true;
                    }
                    if edit_pts_r.len() > if hyst_lane { 1 } else { 2 } { bends.removal_ring(ui, &pt_resp, screen); }
                    if pt_resp.secondary_clicked() && !bends.keeps_point(ui, &pt_resp) && edit_pts_r.len() > if hyst_lane { 1 } else { 2 } { remove_idx = Some(i); *pts_changed_ref = true; }
                    // Gamepad-nav selected-dot highlight (active lane only).
                    if nav_sel_dot == Some(i) {
                        let accent = ui.visuals().selection.stroke.color;
                        let [r8, g8, b8, _] = accent.to_array();
                        for k in 0..5 {
                            let t = (k as f32 + 1.0) / 5.0;
                            let rr = (if nav_editing_dot { 16.0 } else { 12.0 }) * t;
                            let a = ((if nav_editing_dot { 170.0 } else { 120.0 }) * (1.0 - t)) as u8;
                            if a == 0 { continue; }
                            painter.circle_stroke(screen, rr,
                                egui::Stroke::new(2.0_f32, Color32::from_rgba_unmultiplied(r8, g8, b8, a)));
                        }
                        painter.circle_filled(screen, if nav_editing_dot { 6.0 } else { 5.0 }, accent);
                        painter.circle_stroke(screen, if nav_editing_dot { 6.0 } else { 5.0 },
                            egui::Stroke::new(1.5_f32, Color32::WHITE));
                    }
                    let nav_here = nav_sel_dot == Some(i);
                    let col = if pt_resp.hovered() || pt_resp.dragged() || nav_here { Color32::WHITE } else { crate::settings::tinted_gray(190) };
                    painter.circle_filled(screen, 5.0, col);
                    painter.circle_stroke(screen, 5.0, egui::Stroke::new(1.0_f32, crate::settings::tinted_gray(80)));
                    // The dot's output value: always with the grid labels, else while handled.
                    if sgl || pt_resp.hovered() || pt_resp.dragged() {
                        paint_point_value(&painter, rect, screen, if hyst_lane { value_label((py - y_lo) / y_range * TWOWAY_HYST_MAX_PCT, "%") } else { view.value_out(py) });
                    }
                }

                bends.finish(ui, point_down);
                if let Some(idx) = remove_idx { curve_remove_point(new_edit_pts, new_edit_biases, idx); }
                if bg_resp.double_clicked() {
                    if let Some(pos) = bg_resp.interact_pointer_pos() {
                        let [gx_raw, gy_raw] = s2c(pos);
                        let (gxs, gys) = do_snap(gx_raw, gy_raw);
                        let gx = gxs.clamp(x_lo, x_hi); let gy = gys.clamp(y_lo, y_hi);
                        let idx = new_edit_pts.partition_point(|p| p[0] < gx);
                        curve_insert_point(new_edit_pts, new_edit_biases, idx, [gx, gy]);
                        *pts_changed_ref = true; undo_requested = true;
                    }
                }

                // Live layer: band, raw tick, and the held point on the engine's
                // lane - riding the shape the layer morphs that lane into, when
                // one does.
                let geom = TwowayGeom::from_params(rect, &node_data);
                let live = |pk: &str, bk: &str, own_p: &[[f32; 2]], own_b: &[f32]| -> (Vec<[f32; 2]>, Vec<f32>) {
                    crate::layers::curve_tint_keys(ui.ctx(), node_id.0, pk, bk, own_p, own_b)
                        .map(|(p, b, _)| (p, b))
                        .unwrap_or_else(|| (own_p.to_vec(), own_b.to_vec()))
                };
                let (lu, ld) = (live("points", "biases", &pts_up, &biases_up), live("points_dn", "biases_dn", &pts_dn, &biases_dn));
                let has_active = paint_twoway_live(ui, &painter, &geom, node_id, &node_data,
                    (&lu.0, &lu.1), (&ld.0, &ld.1),
                    hyst_lane.then_some((pts_hy.as_slice(), biases_hy.as_slice())), "twtrail",
                    |ch| MULTI_COLORS[ch % MULTI_COLORS.len()]);
                if has_active { request_repaint_throttled(ui.ctx()); }
                if let Some(labels) = legend {
                    paint_curve_legend(&painter, rect, labels, label_inset, |ch| MULTI_COLORS[ch % MULTI_COLORS.len()]);
                }
                // Live reading at the mouse or gamepad cursor, with the labels:
                // on the lane being edited (the Hyst graph reads a band width).
                if sgl && !ui.input(|i| i.pointer.any_down()) {
                    if let Some(at) = graph_reading_pos(ui, rect, bg_resp.hover_pos()) {
                        let (rp, rb): (&[[f32; 2]], &[f32]) = (&new_edit_pts[..], &new_edit_biases[..]);
                        paint_cursor_reading(&painter, rect, at, (x_lo, x_hi, y_lo, y_hi),
                            |x| sample_curve(rp, x, rb),
                            |gx, gy| if hyst_lane {
                                format!("{}  →  band {}", view.value_in(gx), value_label((gy - y_lo) / y_range * TWOWAY_HYST_MAX_PCT, "%"))
                            } else {
                                format!("{}  →  {}", view.value_in(gx), view.value_out(gy))
                            });
                    }
                }

                // Right-click on empty graph → save/load/copy/paste/reset for
                // the *currently-selected* lane only (resolved via
                // `curve_param_keys` inside the header helpers). Loading a
                // curve into a two-way only replaces the active lane, so a
                // user editing the Down lane can paste/load a single-lane
                // curve into it without touching the Up lane.
                let lane_name = if hyst_lane { "Hyst" } else if lane_up { "Up" } else { "Down" };
                let mut menu_mutated = false;
                crate::touch::context_menu(&bg_resp, |ui| {
                    // Graph-only: only points/biases for the active lane are
                    // touched; range / grid / scale / lane toggle stay as-is.
                    if curve_context_menu(ui, node_id, snarl, Some(lane_name)) {
                        menu_mutated = true;
                    }
                });
                if menu_mutated {
                    if let Some(node) = snarl.get_node(node_id) {
                        let (pk, bk) = curve_param_keys(node);
                        let new_pts: Vec<[f32; 2]> = node.params.get(pk).and_then(|v| v.as_array())
                            .map(|arr| arr.iter().filter_map(|p| {
                                let a = p.as_array()?;
                                Some([a.get(0)?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
                            }).collect())
                            .unwrap_or_else(|| vec![[0.0, 0.0], [1.0, 1.0]]);
                        let new_bss: Vec<f32> = node.params.get(bk).and_then(|v| v.as_array())
                            .map(|arr| arr.iter().filter_map(|b| b.as_f64().map(|f| f as f32)).collect())
                            .unwrap_or_default();
                        if hyst_lane {
                            (new_pts_hy, new_biases_hy) = twoway_hyst_points(node);
                            pts_hy_changed  = false;
                            bias_hy_changed = false;
                        } else if lane_up {
                            new_pts_up    = new_pts;
                            new_biases_up = new_bss;
                            pts_up_changed  = false;
                            bias_up_changed = false;
                        } else {
                            new_pts_dn    = new_pts;
                            new_biases_dn = new_bss;
                            pts_dn_changed  = false;
                            bias_dn_changed = false;
                        }
                    }
                }
            });

        // Write back curve changes
        if pts_up_changed || bias_up_changed {
            if let Some(node) = snarl.get_node_mut(node_id) {
                if pts_up_changed { new_biases_up.resize(new_pts_up.len().saturating_sub(1), 0.0); let j: Vec<Value> = new_pts_up.iter().map(|p| serde_json::json!([p[0],p[1]])).collect(); node.params.insert("points".into(), Value::Array(j)); }
                let bj: Vec<Value> = new_biases_up.iter().filter_map(|&b| Number::from_f64(b as f64).map(Value::Number)).collect(); node.params.insert("biases".into(), Value::Array(bj));
            }
        }
        if pts_dn_changed || bias_dn_changed {
            if let Some(node) = snarl.get_node_mut(node_id) {
                if pts_dn_changed { new_biases_dn.resize(new_pts_dn.len().saturating_sub(1), 0.0); let j: Vec<Value> = new_pts_dn.iter().map(|p| serde_json::json!([p[0],p[1]])).collect(); node.params.insert("points_dn".into(), Value::Array(j)); }
                let bj: Vec<Value> = new_biases_dn.iter().filter_map(|&b| Number::from_f64(b as f64).map(Value::Number)).collect(); node.params.insert("biases_dn".into(), Value::Array(bj));
            }
        }

        if pts_hy_changed || bias_hy_changed {
            if let Some(node) = snarl.get_node_mut(node_id) {
                twoway_write_hyst_points(node, &new_pts_hy, &new_biases_hy);
            }
            // A single dot IS the Hyst value.
            if new_pts_hy.len() == 1 { h_pct = new_pts_hy[0][1] * TWOWAY_HYST_MAX_PCT; }
        }
        let hyst_single = new_pts_hy.len() < 2;

        // Controls — each row wrapped so it can be registered as a pinnable element
        let mut changed = false;
        // The settings, in the family's rows (`curve_rows`).
        let vmb = vm;
        let (mut gxd, mut gyd) = (gx_f as f64, gy_f as f64);
        let (rows_changed, rows) = super::curve_rows::curve_settings(
            ui,
            node_id,
            snarl,
            surface.size.x,
            super::curve_rows::CurveSettings {
                sc_t: &mut sc_t,
                abs: Some((&mut abs_on, !vmb)),
                // On an AutoMap curve the picked signal's type sets Vec mode, and the pins
                // are AutoMap, so there is nothing to retype.
                vec: if automap { None } else { Some(&mut vm) },
                snap: &mut snap_on,
                range: match view.unit {
                    Some(unit) => super::curve_rows::CurveRange::Motion { unit, abs: absolute_eff },
                    None => super::curve_rows::CurveRange::Max { i1: &mut i1, o1: &mut o1, floor: 0.001 },
                },
                gx: &mut gxd,
                gy: &mut gyd,
                grid_max: 32.0,
                trail: &mut tm,
                parts: super::curve_rows::CurveParts::ALL,
            },
        );
        changed |= rows_changed;
        gx_f = gxd.round() as usize;
        gy_f = gyd.round() as usize;
        if vm != vmb {
            changed = true;
            let tgt = if vm { SignalType::Vec2 } else { SignalType::Float };
            let wrg = if vm { SignalType::Float } else { SignalType::Vec2 };
            let aw: Vec<(OutPinId, InPinId)> = snarl.wires().collect();
            for (oid, iid) in aw {
                if iid.node == node_id && snarl.get_node(oid.node).and_then(|n| n.outputs.get(oid.output)).map(|p| p.signal_type) == Some(wrg) { snarl.disconnect(oid, iid); }
                if oid.node == node_id && snarl.get_node(iid.node).and_then(|n| n.inputs.get(iid.input)).map(|p| p.signal_type) == Some(wrg) { snarl.disconnect(oid, iid); }
            }
            if let Some(node) = snarl.get_node_mut(node_id) {
                for p in node.inputs.iter_mut()  { p.signal_type = tgt; }
                for p in node.outputs.iter_mut() { p.signal_type = tgt; }
                if vm { node.params.insert("absolute".into(), Value::Bool(true)); }
            }
        }
        super::curve_rows::publish_curve_rows_in_widget(ui, node_id, &rows, false);
        register_exposable_element(ui, node_id, "scale_row", rows.scale);
        register_exposable_element(ui, node_id, "range_row", rows.range);
        register_exposable_element(ui, node_id, "grid_row", rows.grid);
        surface.need(rows.min_w);

        // The band and the crossing between the curves, in bands of pills like the rows
        // above: the band's width, which flips it guards and whether it starts on Up; the
        // crossing's time, and the peak hold with the curve(s) it holds on.
        {
            use super::curve_rows::{pill_bands, real_pill, segmented, word_toggle, word_w};
            let w = surface.size.x;
            let dirs = |hints: [&'static str; 3]| -> [(String, &'static str, &'static str); 3] {
                [("both".to_string(), "↕", hints[0]), ("up".to_string(), "↑", hints[1]), ("down".to_string(), "↓", hints[2])]
            };
            let cells = pill_bands(ui, w, &[130.0, TW_DIR_W, word_w(ui, "start ↑")]);
            let shown = format!("{h_pct:.2}%");
            changed |= ui
                .add_enabled_ui(hyst_single, |ui| {
                    real_pill(ui, node_id, "tw_hyst", cells[0], "hyst|hysteresis", &mut h_pct, &shown, 0.0..=TWOWAY_HYST_MAX_PCT, 0.01,
                        if hyst_single { HYST_HINT } else { HYST_GRAPH_HINT }, 0.5)
                })
                .inner;
            if let Some(d) = segmented(ui, cells[1], &h_dir, &dirs(HYST_DIR_HINTS), ("tw_hyst_dir", node_id.0)) {
                h_dir = d;
                changed = true;
            }
            changed |= word_toggle(ui, cells[2], &mut h_start, "start ↑",
                "Start on Up: at rest the input sits on the Up curve, so a pull from rest\n\
                 follows it from the first sample with no band to clear. The band still\n\
                 applies once the input has moved off rest.", ("tw_start_up", node_id.0));
            publish_widget_row_fields(ui, node_id, "hyst_row", &cells[..3]);
            register_exposable_element(ui, node_id, "hyst_row", cells[0].union(cells[2]));

            let cells = pill_bands(ui, w, &[130.0, 130.0, TW_DIR_W]);
            let shown = format!("{i_ms:.0} ms");
            changed |= real_pill(ui, node_id, "tw_interp", cells[0], "\u{21CC}|crossover", &mut i_ms, &shown, 0.0..=500.0, 1.0,
                "How long the output takes to cross from one curve to the other when the input turns round.", 50.0);
            let shown = format!("{ph_ms:.1} ms");
            changed |= real_pill(ui, node_id, "tw_peak", cells[1], "peak|peak hold", &mut ph_ms, &shown, 0.0..=200.0, 0.5, PEAK_HOLD_HINT, 0.0);
            if let Some(d) = segmented(ui, cells[2], &ph_dir, &dirs(PEAK_DIR_HINTS), ("tw_peak_dir", node_id.0)) {
                ph_dir = d;
                changed = true;
            }
            publish_widget_row_fields(ui, node_id, "interp_row", &cells[..3]);
            register_exposable_element(ui, node_id, "interp_row", cells[0].union(cells[2]));
        }

        if changed || params_changed {
            if let Some(node) = snarl.get_node_mut(node_id) {
                if let Some(n)=Number::from_f64(i1 as f64){node.params.insert("in_max".into(),Value::Number(n));}
                if let Some(n)=Number::from_f64(o1 as f64){node.params.insert("out_max".into(),Value::Number(n));}
                super::curve_rows::set_curve_scale(node, sc_t);
                if let Some(n)=Number::from_f64(h_pct as f64){node.params.insert("hysteresis_pct".into(),Value::Number(n));}
                node.params.insert("hyst_dir".into(),Value::String(h_dir.clone()));
                node.params.insert("hyst_start_up".into(),Value::Bool(h_start));
                if let Some(n)=Number::from_f64(i_ms as f64){node.params.insert("interp_ms".into(),Value::Number(n));}
                if let Some(n)=Number::from_f64(ph_ms as f64){node.params.insert("peak_hold_ms".into(),Value::Number(n));}
                node.params.insert("peak_hold_dir".into(),Value::String(ph_dir.clone()));
                node.params.insert("grid_x".into(),serde_json::json!(gx_f as i64));
                node.params.insert("grid_y".into(),serde_json::json!(gy_f as i64));
                node.params.insert("snap".into(),Value::Bool(snap_on));
                node.params.insert("trail_ms".into(),serde_json::json!(tm));
                node.params.insert("absolute".into(),Value::Bool(abs_on));
                // An AutoMap curve's Vec mode is its picked signal's, not a param.
                if !automap { node.params.insert("vec_mode".into(),Value::Bool(vm)); }
                node.params.insert("active_lane".into(),Value::String(lane_sel.clone()));
            }
        }

        // Channels are added and dropped from the header's stepper.
        surface.end(ui);
    });

    if let Some(rect) = curve_graph_rect {
        register_exposable_element(ui, node_id, "curve", rect);
    }

    undo_requested || pts_up_changed || pts_dn_changed || pts_hy_changed
}

pub(crate) fn render_twoway_lane_toggle(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    container: egui::Vec2,
) {
    let mut lane = snarl.get_node(inner_id)
        .and_then(|n| n.params.get("active_lane").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| "up".to_string());
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(120.0, 22.0));
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Edit:").weak());
        let up = lane == "up";
        let dn = lane == "dn";
        if ui.selectable_label(up, egui::RichText::new("↑ Up")).clicked() && !up { lane = "up".into(); changed = true; }
        if ui.selectable_label(dn, egui::RichText::new("↓ Down")).clicked() && !dn { lane = "dn".into(); changed = true; }
        let hy = lane == "hy";
        if ui.selectable_label(hy, egui::RichText::new("Hyst")).on_hover_text(HYST_GRAPH_TAB_HINT).clicked() && !hy { lane = "hy".into(); changed = true; }
    });
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("active_lane".into(), Value::String(lane));
        }
    }
}

pub(crate) fn render_twoway_curve_only(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    container: egui::Vec2,
    graph_ov: Option<&crate::canvas::node::PinGraphOverride>,
) {
    // No vsync bypass — same rationale as show_response_curve_body.
    let avail = egui::vec2(container.x.max(20.0), container.y.max(20.0));
    let (rect, bg_resp) = ui.allocate_exact_size(avail, egui::Sense::click());
    let bg_for_menu = bg_resp.clone();
    paint_twoway_curve_graph(inner_id, ui, snarl, rect, bg_resp, graph_ov);
    // Right-click on empty graph → save/load/copy/paste/reset for the active
    // lane. The pinned widget doesn't expose the lane toggle, so users edit
    // whichever lane was last selected in the source module (or via the
    // "lane_toggle" pinned row if also pinned).
    let lane_name = snarl.get_node(inner_id)
        .and_then(|n| n.params.get("active_lane").and_then(|v| v.as_str()))
        .map(|s| match s { "dn" => "Down", "hy" => "Hyst", _ => "Up" })
        .unwrap_or("Up");
    crate::touch::context_menu(&bg_for_menu, |ui| {
        curve_context_menu(ui, inner_id, snarl, Some(lane_name));
    });
}

/// Paints both up and down curves of a twoway response curve node into rect.
/// Also handles control-point interaction for the active lane.
pub(crate) fn paint_twoway_curve_graph(
    node_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    rect: egui::Rect,
    bg_resp: egui::Response,
    graph_ov: Option<&crate::canvas::node::PinGraphOverride>,
) {
    let node_data = match snarl.get_node(node_id).cloned() { Some(n) => n, None => return };

    let read_pts = |key: &str| -> Vec<[f32; 2]> {
        node_data.params.get(key).and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|p| {
                let a = p.as_array()?;
                Some([a.get(0)?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
            }).collect())
            .unwrap_or_else(|| vec![[0.0, 0.0], [1.0, 1.0]])
    };
    let read_biases = |key: &str| -> Vec<f32> {
        node_data.params.get(key).and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|b| b.as_f64().map(|f| f as f32)).collect())
            .unwrap_or_default()
    };

    let pts_up    = read_pts("points");
    let biases_up = read_biases("biases");
    let pts_dn    = read_pts("points_dn");
    let biases_dn = read_biases("biases_dn");

    let absolute   = node_data.params.get("absolute").and_then(|v| v.as_bool()).unwrap_or(true);
    let vec_mode   = twoway_vec_mode(&node_data);
    let in_max     = node_data.params.get("in_max").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
    let in_min     = node_data.params.get("in_min").and_then(|v| v.as_f64()).unwrap_or(-1.0) as f32;
    let out_max    = node_data.params.get("out_max").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
    let out_min    = node_data.params.get("out_min").and_then(|v| v.as_f64()).unwrap_or(-1.0) as f32;
    let scale_t    = node_data.params.get("scale_t").and_then(|v| v.as_f64()).map(|f| f as f32).unwrap_or(0.0);
    let grid_x     = node_data.params.get("grid_x").and_then(|v| v.as_i64()).unwrap_or(4).max(1) as usize;
    let grid_y     = node_data.params.get("grid_y").and_then(|v| v.as_i64()).unwrap_or(4).max(1) as usize;
    let snap       = node_data.params.get("snap").and_then(|v| v.as_bool()).unwrap_or(false);
    let active_lane = node_data.params.get("active_lane").and_then(|v| v.as_str()).unwrap_or("up").to_string();
    // TODO: scaled-grid overlay (`show_scaled_grid`) is not implemented for
    // this up/dn-lane renderer yet — the toggle exists and other curve
    // renderers honor it; read kept underscored until the overlay is ported.
    let _ssg       = node_data.params.get("show_scaled_grid").and_then(|v| v.as_bool()).unwrap_or(false);
    let sgl        = graph_ov.and_then(|o| o.show_labels).unwrap_or_else(|| {
        node_data.params.get("show_grid_labels").and_then(|v| v.as_bool()).unwrap_or(MotionUnit::of(&node_data).is_some())
    });

    let absolute_eff = absolute || vec_mode;
    // A motion pick runs on the whole sensor and shows only its view of it.
    let view = CurveView::resolve(Some(&node_data), absolute_eff, scale_t, [in_min, in_max, out_min, out_max]);
    let (x_lo, x_hi) = (view.x_lo, view.x_hi);
    // The Hyst graph's Y is a band width, 0..TWOWAY_HYST_MAX_PCT, in any mode.
    let hyst_lane = active_lane == "hy";
    let (y_lo, y_hi) = if hyst_lane { (0.0, 1.0) } else { (view.y_lo, view.y_hi) };
    let x_range = x_hi - x_lo;
    let y_range = y_hi - y_lo;
    let lane_up = active_lane == "up";
    let lane_ix: u8 = if lane_up { 0 } else if hyst_lane { 2 } else { 1 };

    let legend = curve_channel_labels(&node_data);

    let c2s = |x: f32, y: f32| egui::pos2(
        rect.left() + (x - x_lo) / x_range * rect.width(),
        rect.bottom() - (y - y_lo) / y_range * rect.height(),
    );
    let s2c = |pos: egui::Pos2| -> [f32; 2] {[
        x_lo + (pos.x - rect.left()) / rect.width() * x_range,
        y_lo + (rect.bottom() - pos.y) / rect.height() * y_range,
    ]};

    // Gamepad-nav: publish geometry (global/screen space) + read the selected
    // dot + bias-mode flag, same as the regular/vec curve graph.
    let pass = ui.ctx().cumulative_pass_nr();
    let to_global = ui.ctx().layer_transform_to_global(ui.layer_id())
        .unwrap_or(egui::emath::TSTransform::IDENTITY);
    crate::canvas::viewer::publish_nav_curve_geom(ui.ctx(), node_id.0, (pass, to_global * rect, x_lo, x_hi, y_lo, y_hi));
    let nav_sel: Option<(u64, usize, bool)> = ui.ctx()
        .data(|d| d.get_temp(egui::Id::new(("gp_nav_curve_sel", node_id.0))));
    let nav_sel_dot: Option<usize> = nav_sel.filter(|(p,_,_)| crate::widgets::nav_pass_matches(ui.ctx(), *p)).map(|(_,i,_)| i);
    let nav_editing_dot: bool = nav_sel.map(|(_,_,e)| e).unwrap_or(false);
    let nav_bias = ui.ctx().data(|d|
        d.get_temp::<u64>(egui::Id::new(("gp_nav_curve_bias", node_id.0)))).map_or(false, |p| crate::widgets::nav_pass_matches(ui.ctx(), p));

    let painter = ui.painter_at(rect);
    let (graph_bg, graph_outline) = graph_chrome(graph_ov);
    painter.rect_filled(rect, 2.0, graph_bg);

    // Grid
    let snap_nodes: Vec<f32> = (0..=grid_x).map(|i| i as f32 / grid_x as f32).collect();
    let snap_nodes_y: Vec<f32> = (0..=grid_y).map(|i| i as f32 / grid_y as f32).collect();
    let do_snap = |x: f32, y: f32| -> (f32, f32) {
        if !snap { return (x, y); }
        let u = ((x - x_lo) / x_range).clamp(0.0, 1.0);
        let v = ((y - y_lo) / y_range).clamp(0.0, 1.0);
        let su = snap_nodes.iter().copied().min_by(|a, b| (a-u).abs().partial_cmp(&(b-u).abs()).unwrap()).unwrap_or(u);
        let sv = snap_nodes_y.iter().copied().min_by(|a, b| (a-v).abs().partial_cmp(&(b-v).abs()).unwrap()).unwrap_or(v);
        snap_point(x, y, (x_lo + su * x_range, y_lo + sv * y_range),
            &snap_nodes, &snap_nodes_y, (x_lo, x_range, y_lo, y_range), !hyst_lane)
    };
    publish_nav_curve_snap(ui.ctx(), node_id, snap, &snap_nodes, &snap_nodes_y, (x_lo, x_range, y_lo, y_range), !hyst_lane);
    let gxp: Vec<f32> = (1..grid_x).map(|i| x_lo + i as f32 / grid_x as f32 * x_range).collect();
    let gyp: Vec<f32> = (1..grid_y).map(|i| y_lo + i as f32 / grid_y as f32 * y_range).collect();
    let (grid_faint, grid_axis) = graph_grid_colors(graph_ov);
    let gs = egui::Stroke::new(0.5_f32, grid_faint);
    let gs = if curve_grid_shown(snarl, node_id, graph_ov) { gs } else { egui::Stroke::NONE };
    for &x in &gxp { painter.line_segment([c2s(x, y_lo), c2s(x, y_hi)], gs); }
    for &y in &gyp { painter.line_segment([c2s(x_lo, y), c2s(x_hi, y)], gs); }
    if !hyst_lane { if let Some((a, b)) = identity_span(x_lo, x_hi, y_lo, y_hi) { painter.line_segment([c2s(a, a), c2s(b, b)], egui::Stroke::new(0.5_f32, grid_axis)); } }

    let mut label_inset = egui::Vec2::ZERO;
    if sgl {
        let xl = view.labels_in(&gxp);
        // The Hyst graph's Y is a band width, as a percentage.
        let yl = if hyst_lane {
            axis_labels(&gyp.iter().map(|&y| (y - y_lo) / y_range * TWOWAY_HYST_MAX_PCT).collect::<Vec<_>>(), "%")
        } else {
            view.labels_out(&gyp)
        };
        label_inset = paint_axis_labels(&painter, rect,
            gxp.iter().map(|&x| c2s(x, y_hi).x).zip(xl).collect(),
            gyp.iter().map(|&y| c2s(x_lo, y).y).zip(yl).collect());
    }

    // The lane not being edited, faint in its colour.
    let signal = graph_channel_color(graph_ov, 0);
    for (inact_pts, inact_bias, up) in twoway_dim_curves(lane_up, hyst_lane, absolute_eff, (&pts_up, &biases_up), (&pts_dn, &biases_dn)) {
        paint_twoway_lane(&painter, inact_pts, inact_bias, twoway_lane_color(signal, up), false, &c2s, (x_lo, x_hi, y_lo, y_hi));
    }

    // Active lane — mutable for editing
    let (pts_hy, biases_hy) = twoway_hyst_points(&node_data);
    let (edit_pts, edit_biases) = if hyst_lane { (pts_hy.clone(), biases_hy.clone()) }
        else if lane_up { (pts_up.clone(), biases_up.clone()) } else { (pts_dn.clone(), biases_dn.clone()) };
    let mut new_edit_pts = edit_pts.clone();
    let mut new_edit_biases = edit_biases.clone();
    let mut pts_changed = false;
    let mut bias_changed = false;

    // The lane being edited in its colour, half see-through so the trail riding it in the
    // full colour stands out; the Hyst graph in grey (a one-dot one draws as its flat band).
    if hyst_lane && !new_edit_pts.is_empty() {
        let cp: Vec<egui::Pos2> = (0..=120).map(|i| { let x = x_lo + x_range * i as f32 / 120.0; c2s(x, sample_curve(&new_edit_pts, x, &new_edit_biases).clamp(y_lo, y_hi)) }).collect();
        painter.add(egui::Shape::line(cp, egui::Stroke::new(1.5_f32, crate::settings::tinted_gray(200))));
    } else if !hyst_lane {
        paint_twoway_lane(&painter, &new_edit_pts, &new_edit_biases, twoway_lane_color(signal, lane_up), true, &c2s, (x_lo, x_hi, y_lo, y_hi));
    }
    // A layer on screen changing either lane: its lane over this one, in its colour.
    crate::layers::paint_curve_overlays(ui.ctx(), &painter, node_id.0,
        &[("points", "biases", &pts_up, &biases_up), ("points_dn", "biases_dn", &pts_dn, &biases_dn)],
        |p, b| (0..=120).map(|i| { let x = x_lo + x_range * i as f32 / 120.0; c2s(x, sample_curve(p, x, b).clamp(y_lo, y_hi)) }).collect());

    // Alt-drag bias handles (mouse Alt OR gamepad bias mode).
    let alt_held = ui.input(|i| i.modifiers.alt) || nav_bias;
    let mut bends = crate::touch::BendFingers::begin(ui, ui.id().with(("bends", node_id)));
    if (alt_held || bends.exposed()) && new_edit_pts.len() >= 2 {
        while new_edit_biases.len() < new_edit_pts.len() - 1 { new_edit_biases.push(0.0); }
        for seg in 0..(new_edit_pts.len()-1) {
            let mid_x = (new_edit_pts[seg][0]+new_edit_pts[seg+1][0])*0.5;
            let mid_y = sample_curve(&new_edit_pts, mid_x, &new_edit_biases).clamp(y_lo, y_hi);
            let hpos = c2s(mid_x, mid_y);
            // A zoomed graph (a motion pick's view) leaves points outside it: no
            // hidden handle may catch clicks meant for whatever is drawn there.
            if !rect.expand(8.0).contains(hpos) { continue; }
            let hresp = ui.interact(egui::Rect::from_center_size(hpos, egui::Vec2::splat(14.0)), ui.id().with(("twbh_pin", node_id, lane_ix, seg as u32)), egui::Sense::click_and_drag());
            let finger = bends.finger(ui, hresp.id, hpos);
            if hresp.double_clicked() { new_edit_biases[seg] = 0.0; bias_changed = true; }
            else if hresp.dragged() || finger.is_some() { let dy = -(hresp.drag_delta().y + finger.unwrap_or(0.0)) / rect.height() * y_range; new_edit_biases[seg] = (new_edit_biases[seg] + dy).clamp(-2.0, 2.0); bias_changed = true; }
            let hcol = if hresp.hovered() || hresp.dragged() || finger.is_some() { Color32::from_rgb(255,220,50) } else { Color32::from_rgb(180,140,20) };
            painter.circle_filled(hpos, bends.dot_radius(4.0), hcol);
            painter.circle_stroke(hpos, bends.dot_radius(4.0), egui::Stroke::new(1.0_f32, crate::settings::tinted_gray(100)));
        }
    }

    // Control point handles
    let mut remove_idx: Option<usize> = None;
    let mut point_down = false;
    for i in 0..edit_pts.len() {
        let [px, py] = edit_pts[i];
        let screen = c2s(px, py);
        // A zoomed graph (a motion pick's view) leaves points outside it: no
        // hidden handle may catch clicks meant for whatever is drawn there.
        if !rect.expand(8.0).contains(screen) { continue; }
        let pt_id  = ui.id().with(("twpt_pin", node_id, lane_ix, i as u32));
        let pt_resp = ui.interact(egui::Rect::from_center_size(screen, egui::Vec2::splat(12.0)), pt_id, egui::Sense::click_and_drag());
        point_down |= pt_resp.is_pointer_button_down_on() || pt_resp.dragged();
        let oid = ui.id().with(("twpt_orig_pin", node_id, lane_ix, i as u32));
        if pt_resp.drag_started() && !alt_held { ui.ctx().data_mut(|d| d.insert_temp(oid, [px, py, 0.0f32, 0.0f32])); }
        if pt_resp.dragged() && !alt_held {
            let prev = ui.ctx().data(|d| d.get_temp::<[f32;4]>(oid)).unwrap_or([px, py, 0.0, 0.0]);
            let dd = pt_resp.drag_delta();
            let (ax, ay) = (prev[2]+dd.x, prev[3]+dd.y);
            ui.ctx().data_mut(|d| d.insert_temp(oid, [prev[0], prev[1], ax, ay]));
            let nx = prev[0] + ax * x_range / rect.width();
            let ny = prev[1] - ay * y_range / rect.height();
            let lox = new_edit_pts.get(i.wrapping_sub(1)).map(|p| p[0]+0.001).unwrap_or(x_lo);
            let hix = new_edit_pts.get(i+1).map(|p| p[0]-0.001).unwrap_or(x_hi);
            let (sx, sy) = do_snap(nx, ny);
            new_edit_pts[i] = [sx.clamp(lox, hix), sy.clamp(y_lo, y_hi)];
            pts_changed = true;
        }
        if pt_resp.drag_stopped() { ui.ctx().data_mut(|d| d.remove_temp::<[f32;4]>(oid)); }
        // Double-click: onto the 1:1 line — output equal to its input.
        if pt_resp.double_clicked() && !hyst_lane {
            let lo = if absolute_eff { 0.0 } else { -1.0 };
            new_edit_pts[i][1] = new_edit_pts[i][0].clamp(lo, 1.0);
            pts_changed = true;
        }
        if edit_pts.len() > if hyst_lane { 1 } else { 2 } { bends.removal_ring(ui, &pt_resp, screen); }
        if pt_resp.secondary_clicked() && !bends.keeps_point(ui, &pt_resp) && edit_pts.len() > if hyst_lane { 1 } else { 2 } { remove_idx = Some(i); pts_changed = true; }
        // Gamepad-nav selected-dot highlight (active lane).
        if nav_sel_dot == Some(i) {
            let accent = ui.visuals().selection.stroke.color;
            let [r8, g8, b8, _] = accent.to_array();
            for k in 0..5 {
                let t = (k as f32 + 1.0) / 5.0;
                let rr = (if nav_editing_dot { 16.0 } else { 12.0 }) * t;
                let a = ((if nav_editing_dot { 170.0 } else { 120.0 }) * (1.0 - t)) as u8;
                if a == 0 { continue; }
                painter.circle_stroke(screen, rr,
                    egui::Stroke::new(2.0_f32, Color32::from_rgba_unmultiplied(r8, g8, b8, a)));
            }
            painter.circle_filled(screen, if nav_editing_dot { 6.0 } else { 5.0 }, accent);
            painter.circle_stroke(screen, if nav_editing_dot { 6.0 } else { 5.0 },
                egui::Stroke::new(1.5_f32, Color32::WHITE));
        }
        let nav_here = nav_sel_dot == Some(i);
        let col = if pt_resp.hovered() || pt_resp.dragged() || nav_here { Color32::WHITE } else { crate::settings::tinted_gray(190) };
        painter.circle_filled(screen, 5.0, col);
        painter.circle_stroke(screen, 5.0, egui::Stroke::new(1.0_f32, crate::settings::tinted_gray(80)));
        // The dot's output value: always with the grid labels, else while handled.
        if sgl || pt_resp.hovered() || pt_resp.dragged() {
            paint_point_value(&painter, rect, screen, if hyst_lane { value_label((py - y_lo) / y_range * TWOWAY_HYST_MAX_PCT, "%") } else { view.value_out(py) });
        }
    }

    // Remove (right-click) / add (double-click) — biases stay on their segments.
    bends.finish(ui, point_down);
    if let Some(idx) = remove_idx { curve_remove_point(&mut new_edit_pts, &mut new_edit_biases, idx); }
    if bg_resp.double_clicked() {
        if let Some(pos) = bg_resp.interact_pointer_pos() {
            let [gx_raw, gy_raw] = s2c(pos);
            let (gxs, gys) = do_snap(gx_raw, gy_raw);
            let gx = gxs.clamp(x_lo, x_hi); let gy = gys.clamp(y_lo, y_hi);
            let idx = new_edit_pts.partition_point(|p| p[0] < gx);
            curve_insert_point(&mut new_edit_pts, &mut new_edit_biases, idx, [gx, gy]);
            pts_changed = true;
        }
    }

    // Write back
    if (pts_changed || bias_changed) && hyst_lane {
        if let Some(node) = snarl.get_node_mut(node_id) {
            twoway_write_hyst_points(node, &new_edit_pts, &new_edit_biases);
        }
    } else if pts_changed || bias_changed {
        if let Some(node) = snarl.get_node_mut(node_id) {
            let pts_key   = if lane_up { "points" }    else { "points_dn" };
            let bias_key  = if lane_up { "biases" }    else { "biases_dn" };
            if pts_changed {
                new_edit_biases.resize(new_edit_pts.len().saturating_sub(1), 0.0);
                let j: Vec<Value> = new_edit_pts.iter().map(|p| serde_json::json!([p[0], p[1]])).collect();
                node.params.insert(pts_key.into(), Value::Array(j));
            }
            let bj: Vec<Value> = new_edit_biases.iter().filter_map(|&b| Number::from_f64(b as f64).map(Value::Number)).collect();
            node.params.insert(bias_key.into(), Value::Array(bj));
        }
    }

    // Live layer: band, raw tick, and the held point on the engine's lane -
    // riding the shape a layer morphs that lane into, when one does.
    let geom = TwowayGeom::from_params(rect, &node_data);
    let live = |pk: &str, bk: &str, own_p: &[[f32; 2]], own_b: &[f32]| -> (Vec<[f32; 2]>, Vec<f32>) {
        crate::layers::curve_tint_keys(ui.ctx(), node_id.0, pk, bk, own_p, own_b)
            .map(|(p, b, _)| (p, b))
            .unwrap_or_else(|| (own_p.to_vec(), own_b.to_vec()))
    };
    let (lu, ld) = (live("points", "biases", &pts_up, &biases_up), live("points_dn", "biases_dn", &pts_dn, &biases_dn));
    let has_active = paint_twoway_live(ui, &painter, &geom, node_id, &node_data,
        (&lu.0, &lu.1), (&ld.0, &ld.1),
        hyst_lane.then_some((pts_hy.as_slice(), biases_hy.as_slice())), "twtrail_pin",
        |ch| graph_channel_color(graph_ov, ch));
    if has_active { request_repaint_throttled(ui.ctx()); }
    if let Some(labels) = legend {
        paint_curve_legend(&painter, rect, labels, label_inset, |ch| graph_channel_color(graph_ov, ch));
    }
    // Live reading at the mouse or gamepad cursor, with the labels: on the
    // lane being edited (the Hyst graph reads a band width).
    if sgl && !ui.input(|i| i.pointer.any_down()) {
        if let Some(at) = graph_reading_pos(ui, rect, bg_resp.hover_pos()) {
            paint_cursor_reading(&painter, rect, at, (x_lo, x_hi, y_lo, y_hi),
                |x| sample_curve(&new_edit_pts, x, &new_edit_biases),
                |gx, gy| if hyst_lane {
                    format!("{}  →  band {}", view.value_in(gx), value_label((gy - y_lo) / y_range * TWOWAY_HYST_MAX_PCT, "%"))
                } else {
                    format!("{}  →  {}", view.value_in(gx), view.value_out(gy))
                });
        }
    }

    // Optional override frame, drawn last so it sits above the graph content.
    if let Some(stroke) = graph_outline {
        painter.rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
    }
}

/// The Two-way curve's lane picker, and a ↕ ↑ ↓ picker, at 1×.
const TW_LANE_W: f32 = 210.0;
const TW_DIR_W: f32 = 96.0;

/// Hover text for the two-way curve's hysteresis band.
const HYST_HINT: &str = "Band the input must come back by before the lane flips (shaded on the graph).\n\
    Input noise smaller than this never moves the output, with no lag in the\n\
    direction of travel. Set it just above the input's peak-to-peak jitter —\n\
    watch the tick under the graph stay inside the shaded band.";

/// The Hyst row's direction picker and "Start ↑" toggle, shared by the body and
/// the pinned row. Returns whether either changed, and their two rects (for
/// gamepad nav, in that order).
fn twoway_hyst_extras(ui: &mut egui::Ui, dir: &mut String, start_up: &mut bool, small: bool) -> (bool, [egui::Rect; 2]) {
    let txt = |s: &str| if small { egui::RichText::new(s).small() } else { egui::RichText::new(s) };
    let (mut changed, group) = twoway_dir_picker(ui, dir, HYST_DIR_HINTS, small);
    let r = ui.checkbox(start_up, txt("Start ↑")).on_hover_text(
        "Start on Up: at rest the input sits on the Up curve, so a pull from rest\n\
         follows it from the first sample with no band to clear. The band still\n\
         applies once the input has moved off rest.");
    changed |= r.changed();
    (changed, [group, r.rect])
}

/// Hover texts for the Hyst row's ↕ ↑ ↓.
const HYST_DIR_HINTS: [&str; 3] = [
    "The band guards both flips: a press and a release each have to clear it",
    "The band guards only the press (Down → Up). A release flips to Down at once",
    "The band guards only the release (Up → Down). A press flips to Up at once",
];
/// Hover texts for Peak hold's ↕ ↑ ↓.
const PEAK_DIR_HINTS: [&str; 3] = [
    "Hold peaks on the press and the release",
    "Hold peaks on the press (Up curve) only — a release follows its curve at once",
    "Hold peaks on the release (Down curve) only",
];

/// A ↕ ↑ ↓ picker for a "both" / "up" / "down" param, with a hover text per
/// choice. Returns whether it changed, and its rect (for gamepad nav).
fn twoway_dir_picker(ui: &mut egui::Ui, dir: &mut String, hints: [&str; 3], small: bool) -> (bool, egui::Rect) {
    let mut changed = false;
    let rect = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for ((val, glyph), hint) in [("both", "↕"), ("up", "↑"), ("down", "↓")].into_iter().zip(hints) {
            let t = if small { egui::RichText::new(glyph).small() } else { egui::RichText::new(glyph) };
            if ui.selectable_label(dir == val, t).on_hover_text(hint).clicked() && dir != val {
                *dir = val.to_string();
                changed = true;
            }
        }
    }).response.rect;
    (changed, rect)
}

/// Hover text for Peak hold.
const PEAK_HOLD_HINT: &str = "Keep a curve peak up for at least this long (0 = off).\n\
    A pad reports every few ms, so a fast pull can step right over a narrow\n\
    peak, and one report on it is too short for a game to catch. With this on,\n\
    the highest the curve got across each step is put out and held. A flip\n\
    between curves drops it at once. ↕ ↑ ↓ picks the curve(s) it holds on.";

/// Hover text for the Hyst tab.
const HYST_GRAPH_TAB_HINT: &str = "Edit how wide the hysteresis band is along the input.\n\
    One dot is a flat band set by the Hyst value; add dots to vary it, e.g. no\n\
    band near rest and a wide one across a noisy resistance shelf.";
/// Hover text for the Hyst value while the Hyst graph has several dots.
const HYST_GRAPH_HINT: &str = "Set by the Hyst graph. Remove its dots down to one to edit it here.";

/// The Hyst graph's dots as the editor shows them: the stored graph at two
/// dots or more, else one dot at the Hyst value's height (Y 0..1 = 0..
/// `TWOWAY_HYST_MAX_PCT` %), at the X it was last left at.
pub(crate) fn twoway_hyst_points(n: &NodeData) -> (Vec<[f32; 2]>, Vec<f32>) {
    let pts: Vec<[f32; 2]> = n.params.get("hyst_points").and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|p| {
            let a = p.as_array()?;
            Some([a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
        }).collect())
        .unwrap_or_default();
    if pts.len() >= 2 {
        let biases = n.params.get("hyst_biases").and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|b| b.as_f64().map(|f| f as f32)).collect())
            .unwrap_or_default();
        return (pts, biases);
    }
    let pct = n.params.get("hysteresis_pct").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;
    let x = pts.first().map_or(0.0, |p| p[0]);
    (vec![[x, (pct / TWOWAY_HYST_MAX_PCT).clamp(0.0, 1.0)]], Vec::new())
}

/// Store an edited Hyst graph. A single dot is written as the Hyst value (its
/// height), so the value box and the dot stay one setting.
pub(crate) fn twoway_write_hyst_points(n: &mut NodeData, pts: &[[f32; 2]], biases: &[f32]) {
    let num = |f: f32| Number::from_f64(f as f64).map_or(Value::Null, Value::Number);
    if let [[x, y]] = pts {
        n.params.insert("hysteresis_pct".into(), num(y.clamp(0.0, 1.0) * TWOWAY_HYST_MAX_PCT));
        n.params.insert("hyst_points".into(), serde_json::json!([[x, y]]));
        n.params.insert("hyst_biases".into(), serde_json::json!([]));
    } else {
        let mut b = biases.to_vec();
        b.resize(pts.len().saturating_sub(1), 0.0);
        n.params.insert("hyst_points".into(), Value::Array(pts.iter().map(|p| serde_json::json!([p[0], p[1]])).collect()));
        n.params.insert("hyst_biases".into(), Value::Array(b.into_iter().map(num).collect()));
    }
}

/// The curves drawn dimmed behind the one being edited: the other lane, or
/// both behind the Hyst graph (to place the band against their features —
/// only in Abs / Vec, where they share its 0..1 Y).
fn twoway_dim_curves<'a>(
    lane_up: bool, hyst_lane: bool, absolute_eff: bool,
    up: (&'a [[f32; 2]], &'a [f32]), dn: (&'a [[f32; 2]], &'a [f32]),
) -> Vec<(&'a [[f32; 2]], &'a [f32], bool)> {
    let (up, dn) = ((up.0, up.1, true), (dn.0, dn.1, false));
    if hyst_lane { if absolute_eff { vec![up, dn] } else { Vec::new() } }
    else if lane_up { vec![dn] } else { vec![up] }
}

/// The colour a two-way curve's lane is drawn in, and its trail: Up in the signal's
/// colour, Down in its opposite - blue for the stock red, else the hue across the wheel.
pub(crate) fn twoway_lane_color(signal: Color32, up: bool) -> Color32 {
    if up {
        return signal;
    }
    if signal == MULTI_COLORS[0] {
        return MULTI_COLORS[2];
    }
    let mut hsva = egui::ecolor::Hsva::from(signal);
    hsva.h = (hsva.h + 0.5).fract();
    Color32::from(hsva)
}

/// One lane of a two-way curve across its graph (`(x_lo, x_hi, y_lo, y_hi)`, `c2s` its
/// mapping to the screen) in its colour: half see-through and a little thicker while it is
/// the lane being edited, fainter while it isn't, so the trail riding it in the full colour
/// makes it whole where the signal has been.
fn paint_twoway_lane(
    painter: &egui::Painter,
    pts: &[[f32; 2]],
    biases: &[f32],
    col: Color32,
    edited: bool,
    c2s: &impl Fn(f32, f32) -> egui::Pos2,
    (x_lo, x_hi, y_lo, y_hi): (f32, f32, f32, f32),
) {
    if pts.len() < 2 {
        return;
    }
    let (alpha, width): (f32, f32) = if edited { (0.5, 2.5) } else { (0.25, 2.0) };
    let line: Vec<egui::Pos2> = (0..=120)
        .map(|i| {
            let x = x_lo + (x_hi - x_lo) * i as f32 / 120.0;
            c2s(x, sample_curve(pts, x, biases).clamp(y_lo, y_hi))
        })
        .collect();
    painter.add(egui::Shape::line(line, egui::Stroke::new(width, col.gamma_multiply(alpha))));
}

/// Where a two-way curve graph sits, for the live overlay.
pub(crate) struct TwowayGeom {
    pub rect: egui::Rect,
    pub x_lo: f32, pub x_hi: f32, pub y_lo: f32, pub y_hi: f32,
    pub absolute_eff: bool,
    pub in_min: f32, pub in_max: f32,
    pub scale_t: f32,
    /// Hysteresis as the engine applies it, in input units.
    pub hyst: TwowayHyst,
}

impl TwowayGeom {
    fn from_params(rect: egui::Rect, n: &NodeData) -> Self {
        let f = |k: &str, d: f64| n.params.get(k).and_then(|v| v.as_f64()).unwrap_or(d) as f32;
        let absolute_eff = n.params.get("absolute").and_then(|v| v.as_bool()).unwrap_or(true) || twoway_vec_mode(n);
        let scale_t = f("scale_t", 0.0);
        let view = CurveView::of(n, absolute_eff, scale_t);
        // The Hyst graph's Y is a band width: 0..1 in any mode.
        let (y_lo, y_hi) = if n.params.get("active_lane").and_then(|v| v.as_str()) == Some("hy") {
            (0.0, 1.0)
        } else {
            (view.y_lo, view.y_hi)
        };
        TwowayGeom {
            rect, x_lo: view.x_lo, x_hi: view.x_hi, y_lo, y_hi, absolute_eff,
            in_min: view.in_min, in_max: view.in_max,
            scale_t,
            hyst: TwowayHyst::from_params(&curve_run_params(n), absolute_eff),
        }
    }
    /// Top of the tracked input range (a magnitude's top in Abs / Vec mode).
    fn in_hi(&self) -> f32 {
        if self.absolute_eff { self.in_max.abs() } else { self.in_max }
    }
    fn c2s(&self, x: f32, y: f32) -> egui::Pos2 {
        egui::pos2(
            self.rect.left() + (x - self.x_lo) / (self.x_hi - self.x_lo) * self.rect.width(),
            self.rect.bottom() - (y - self.y_lo) / (self.y_hi - self.y_lo) * self.rect.height(),
        )
    }
    /// An input value's graph X, through the range and the Log/Exp scale.
    fn gx(&self, v: f32) -> f32 {
        if self.absolute_eff {
            let abs_max = self.in_max.abs().max(f32::EPSILON);
            curve_scale((v.abs() / abs_max).clamp(0.0, 1.0), self.scale_t)
        } else {
            let inr = (self.in_max - self.in_min).abs().max(f32::EPSILON);
            let norm = ((v - self.in_min) / inr * 2.0 - 1.0).clamp(-1.0, 1.0);
            norm.signum() * curve_scale(norm.abs(), self.scale_t)
        }
    }
    /// The hysteresis band as a full-height strip from input `a` to `b`, with
    /// the edge at `edge` drawn as the line crossing it flips the lane.
    fn paint_band(&self, painter: &egui::Painter, a: f32, b: f32, edge: f32, col: Color32, glyph: &str) {
        let (xa, xb) = (self.c2s(self.gx(a), self.y_lo).x, self.c2s(self.gx(b), self.y_lo).x);
        let (l, r) = (xa.min(xb), xa.max(xb));
        // At least a sliver, so a small band still reads at small graph sizes.
        let (l, r) = if r - l < 2.0 { let c = (l + r) * 0.5; (c - 1.0, c + 1.0) } else { (l, r) };
        let [cr, cg, cb, _] = col.to_array();
        painter.rect_filled(
            egui::Rect::from_x_y_ranges(l..=r, self.rect.top()..=self.rect.bottom()),
            0.0, Color32::from_rgba_unmultiplied(cr, cg, cb, 34));
        let ex = self.c2s(self.gx(edge), self.y_lo).x;
        painter.line_segment([egui::pos2(ex, self.rect.top()), egui::pos2(ex, self.rect.bottom())],
            egui::Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(cr, cg, cb, 140)));
        painter.text(egui::pos2(ex, self.rect.top() + 1.0), egui::Align2::CENTER_TOP, glyph,
            crate::settings::graph_font(9.0), Color32::from_rgba_unmultiplied(cr, cg, cb, 200));
    }
}

/// The live layer of a two-way curve graph. Per channel: the hysteresis band
/// behind the engine's held point (input wandering inside it changes nothing;
/// crossing its edge flips the lane), the raw input as a tick on the floor, and
/// the trail and arrow at the held point on the lane the engine is on. With no
/// live input, the band a pull from rest must clear before the Up lane engages
/// (none with "Start on Up").
/// Returns whether any channel was live.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_twoway_live(
    ui: &egui::Ui,
    painter: &egui::Painter,
    g: &TwowayGeom,
    node_id: NodeId,
    node: &NodeData,
    up: (&[[f32; 2]], &[f32]),
    dn: (&[[f32; 2]], &[f32]),
    // Set while the Hyst graph is being edited: the live dot rides it instead.
    hyst_curve: Option<(&[[f32; 2]], &[f32])>,
    salt: &str,
    color: impl Fn(usize) -> Color32,
) -> bool {
    let n_channels = curve_channels(node);
    let trail_ms = node.params.get("trail_ms").and_then(|v| v.as_i64()).unwrap_or(300).clamp(0, TRAIL_MS_MAX);
    let trail_dur = std::time::Duration::from_millis(trail_ms as u64);
    let now = std::time::Instant::now();
    let x_range = g.x_hi - g.x_lo;
    let mut has_active = false;
    for ch in 0..n_channels {
        let Some(raw) = node.extra.last_signals.get(ch).and_then(|s| s.as_ref()).map(sig_f32) else { continue };
        has_active = true;
        // The engine's tracker rides after the inputs as Vec4(held, lane, crossover, shown
        // y): the point the curves are read at, and where the output stands while it crosses
        // over from one lane to the other.
        let (held, lane_up, shown_y) = match node.extra.last_signals.get(n_channels + ch) {
            Some(Some(Signal::Vec4(v))) => (v.x, v.y >= 0.0, (!v.w.is_nan()).then_some(v.w)),
            Some(Some(Signal::Vec2(v))) => (v.x, v.y >= 0.0, None),
            _ => (if g.absolute_eff { raw.abs() } else { raw }, true, None),
        };
        let (apts, abias) = if lane_up { up } else { dn };
        let signal = color(ch);
        // Everything drawn for the lane the engine is on, in that lane's colour.
        let ch_col = twoway_lane_color(signal, lane_up);

        // Band: behind the held point, against the lane's direction.
        // Clamped to the input range: at rest on the Up lane there is no band
        // below to draw.
        let band = g.hyst.band_for(lane_up, held);
        let edge = (if lane_up { held - band } else { held + band }).clamp(g.hyst.rest, g.in_hi());
        if (edge - held).abs() > f32::EPSILON {
            g.paint_band(painter, held, edge, edge, ch_col, if lane_up { "↓" } else { "↑" });
        }
        // Raw input tick on the floor — inside the band it moves, the dot doesn't.
        let rx = g.c2s(g.gx(raw), g.y_lo).x;
        painter.line_segment([egui::pos2(rx, g.rect.bottom()), egui::pos2(rx, g.rect.bottom() - 7.0)],
            egui::Stroke::new(2.0_f32, Color32::from_rgba_unmultiplied(ch_col.r(), ch_col.g(), ch_col.b(), 220)));

        let graph_x = g.gx(held);
        if let Some((hp, hb)) = hyst_curve {
            // On the Hyst graph: the band in force, at the held point.
            let p = g.c2s(graph_x, sample_curve(hp, graph_x, hb).clamp(0.0, 1.0));
            painter.circle_filled(p, 4.0, Color32::from_rgba_unmultiplied(ch_col.r(), ch_col.g(), ch_col.b(), 230));
            continue;
        }
        let on_lane_y = sample_curve(apts, graph_x, abias).clamp(g.y_lo, g.y_hi);
        let graph_y = shown_y.map_or(on_lane_y, |y| y.clamp(g.y_lo, g.y_hi));

        // A trail per lane, each fed while the engine is on it and fading on its own clock,
        // so a lane switch doesn't wipe where the signal just was. Coming back to a lane, a
        // break (`NaN`) goes in first: the trail doesn't join across what it skipped.
        let lane_id: u8 = if lane_up { 0 } else { 1 };
        type Trail = std::collections::VecDeque<(f32, std::time::Instant)>;
        let tids = [0u8, 1].map(|l| ui.id().with((salt, node_id, ch as u32, l)));
        let tlid = ui.id().with((salt, "lane", node_id, ch as u32));
        let prev_lane_id = ui.data(|d| d.get_temp::<u8>(tlid)).unwrap_or(lane_id);
        let mut bufs: [Trail; 2] = tids.map(|id| ui.data(|d| d.get_temp::<Trail>(id).unwrap_or_default()));
        if trail_ms > 0 {
            let cur = &mut bufs[lane_id as usize];
            if prev_lane_id != lane_id && !cur.is_empty() {
                cur.push_back((f32::NAN, now));
                cur.push_back((graph_x, now));
            } else {
                push_trail_sample(cur, graph_x, now, trail_dur);
            }
            for b in &mut bufs {
                while b.front().is_some_and(|&(_, t)| now.duration_since(t) > trail_dur) { b.pop_front(); }
            }
        } else {
            bufs.iter_mut().for_each(|b| b.clear());
        }
        ui.data_mut(|d| {
            for (id, b) in tids.iter().zip(&bufs) { d.insert_temp(*id, b.clone()); }
            d.insert_temp(tlid, lane_id);
        });

        // Each trail on its own lane, in that lane's colour, resampling the curve between
        // x positions to follow its shape.
        for (l, buf) in bufs.iter().enumerate() {
            let on_up = l == 0;
            let (lpts, lbias) = if on_up { up } else { dn };
            let lc = twoway_lane_color(signal, on_up);
            let samples: Vec<(f32, std::time::Instant)> = buf.iter().copied().collect();
            for w in samples.windows(2) {
                let (x0, _) = w[0]; let (x1, t1) = w[1];
                if x0.is_nan() || x1.is_nan() { continue; }
                let age = now.duration_since(t1).as_secs_f32() / trail_dur.as_secs_f32().max(0.001);
                let tc = lc.gamma_multiply(1.0 - age.clamp(0.0, 1.0));
                let steps = (((x1 - x0).abs() / x_range * 80.0) as usize).max(1);
                let line: Vec<egui::Pos2> = (0..=steps)
                    .map(|s| {
                        let ix = x0 + (x1 - x0) * s as f32 / steps as f32;
                        g.c2s(ix, sample_curve(lpts, ix, lbias).clamp(g.y_lo, g.y_hi))
                    })
                    .collect();
                painter.add(egui::Shape::line(line, egui::Stroke::new(2.5_f32, tc)));
            }
        }

        // Arrow along the curve, pointing the lane's way - between the lanes while the
        // output crosses over after a switch, dashed on to where it is going.
        let head = g.c2s(graph_x, graph_y);
        let lane_at = g.c2s(graph_x, on_lane_y);
        if (head.y - lane_at.y).abs() > 1.5 {
            painter.extend(egui::Shape::dashed_line(&[head, lane_at], egui::Stroke::new(1.5_f32, ch_col.gamma_multiply(0.7)), 3.0, 2.0));
            painter.circle_stroke(lane_at, 3.0, egui::Stroke::new(1.0_f32, ch_col.gamma_multiply(0.7)));
        }
        let eps = x_range * 0.015;
        let (x_a, x_b) = if lane_up {
            ((graph_x - eps).clamp(g.x_lo, g.x_hi), (graph_x + eps).clamp(g.x_lo, g.x_hi))
        } else {
            ((graph_x + eps).clamp(g.x_lo, g.x_hi), (graph_x - eps).clamp(g.x_lo, g.x_hi))
        };
        let p_a = g.c2s(x_a, sample_curve(apts, x_a, abias).clamp(g.y_lo, g.y_hi));
        let p_b = g.c2s(x_b, sample_curve(apts, x_b, abias).clamp(g.y_lo, g.y_hi));
        let tang = p_b - p_a;
        let fwd = tang / tang.length().max(0.001);
        let perp = egui::vec2(-fwd.y, fwd.x);
        let r = 6.0f32;
        let (tip, l, rp) = (head + fwd * r, head - fwd * (r * 0.5) + perp * (r * 0.7), head - fwd * (r * 0.5) - perp * (r * 0.7));
        painter.add(egui::Shape::convex_polygon(vec![tip, l, rp],
            Color32::from_rgba_unmultiplied(ch_col.r(), ch_col.g(), ch_col.b(), 230), egui::Stroke::NONE));
    }
    let rest_band = g.hyst.band_for(false, g.hyst.rest);
    if !has_active && !g.hyst.start_up && rest_band > 0.0 {
        // At rest: the band a pull has to clear before the Up lane engages.
        let (a, b) = (g.hyst.rest, (g.hyst.rest + rest_band).min(g.in_hi()));
        g.paint_band(painter, a, b, b, crate::settings::tinted_gray(170), "↑");
    }
    has_active
}

pub(crate) fn render_twoway_hyst_row(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    container: egui::Vec2,
) {
    let (mut h_pct, mut h_dir, mut h_start) = snarl.get_node(inner_id).map(|n| (
        n.params.get("hysteresis_pct").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32,
        n.params.get("hyst_dir").and_then(|v| v.as_str()).unwrap_or("both").to_string(),
        n.params.get("hyst_start_up").and_then(|v| v.as_bool()).unwrap_or(false),
    )).unwrap_or((0.5, "both".to_string(), false));
    let hyst_single = snarl.get_node(inner_id).is_none_or(|n| twoway_hyst_points(n).0.len() < 2);
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(300.0, 22.0));
    let mut changed = false;
    let mut fr = [egui::Rect::NOTHING; 3];
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Hyst").weak());
        let r = ui.add_enabled(hyst_single, egui::DragValue::new(&mut h_pct).speed(0.01).range(0.0f32..=TWOWAY_HYST_MAX_PCT).suffix("%"))
            .on_hover_text(HYST_HINT).on_disabled_hover_text(HYST_GRAPH_HINT);
        fr[0] = r.rect; changed |= r.changed();
        let (c, rects) = twoway_hyst_extras(ui, &mut h_dir, &mut h_start, false);
        changed |= c;
        fr[1] = rects[0]; fr[2] = rects[1];
    });
    publish_nav_field_rects(ui, inner_id, &fr);
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            if let Some(n) = Number::from_f64(h_pct as f64) { node.params.insert("hysteresis_pct".into(), Value::Number(n)); }
            node.params.insert("hyst_dir".into(), Value::String(h_dir));
            node.params.insert("hyst_start_up".into(), Value::Bool(h_start));
        }
    }
}

pub(crate) fn render_twoway_interp_row(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    container: egui::Vec2,
) {
    let (mut i_ms, mut ph_ms, mut ph_dir) = snarl.get_node(inner_id).map(|n| (
        n.params.get("interp_ms").and_then(|v| v.as_f64()).unwrap_or(50.0) as f32,
        n.params.get("peak_hold_ms").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
        n.params.get("peak_hold_dir").and_then(|v| v.as_str()).unwrap_or("up").to_string(),
    )).unwrap_or((50.0, 0.0, "up".to_string()));
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(360.0, 22.0));
    let mut changed = false;
    let mut fr = [egui::Rect::NOTHING; 3];
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Interp").weak());
        let r = ui.add(egui::DragValue::new(&mut i_ms).speed(1.0).range(0.0f32..=500.0f32).suffix("ms"));
        fr[0] = r.rect; changed |= r.changed();
        ui.label(egui::RichText::new("Peak hold").weak()).on_hover_text(PEAK_HOLD_HINT);
        let r = ui.add(egui::DragValue::new(&mut ph_ms).speed(0.5).range(0.0f32..=200.0f32).suffix("ms")).on_hover_text(PEAK_HOLD_HINT);
        fr[1] = r.rect; changed |= r.changed();
        let (c, r) = twoway_dir_picker(ui, &mut ph_dir, PEAK_DIR_HINTS, false);
        fr[2] = r; changed |= c;
    });
    publish_nav_field_rects(ui, inner_id, &fr);
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            if let Some(n) = Number::from_f64(i_ms as f64) { node.params.insert("interp_ms".into(), Value::Number(n)); }
            if let Some(n) = Number::from_f64(ph_ms as f64) { node.params.insert("peak_hold_ms".into(), Value::Number(n)); }
            node.params.insert("peak_hold_dir".into(), Value::String(ph_dir));
        }
    }
}

#[cfg(test)]
mod twoway_tests {
    use super::*;

    // The Down lane wears the signal's opposite: blue for the stock red, the hue across
    // the wheel for any other; the Up lane the signal itself.
    #[test]
    fn the_down_lane_is_the_signals_opposite() {
        assert_eq!(twoway_lane_color(MULTI_COLORS[0], true), MULTI_COLORS[0]);
        assert_eq!(twoway_lane_color(MULTI_COLORS[0], false), MULTI_COLORS[2]);
        let green = egui::Color32::from_rgb(40, 200, 40);
        let opp = twoway_lane_color(green, false);
        assert!(opp.r() > 150 && opp.g() < 100 && opp.b() > 150, "green's opposite is magenta: {opp:?}");
    }

    // The trail of where the signal was on one lane stays, fading on its own clock, when
    // the engine flips to the other lane - it used to vanish the instant the lane switched.
    #[test]
    fn a_lane_switch_keeps_the_trail() {
        let desc = flexinput_modules::all_modules()
            .into_iter()
            .map(|r| r.descriptor)
            .find(|d| d.id == "module.twoway_response_curve")
            .expect("registered");
        let mut node = NodeData::from(&desc);
        node.params.insert("trail_ms".into(), serde_json::json!(1000));
        let n = curve_channels(&node);
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(200.0, 200.0));
        let pts = [[0.0, 0.0], [1.0, 1.0]];
        let mut ids: Option<(egui::Id, egui::Id)> = None;
        // Up the Up lane, then over to Down partway.
        for (k, (held, up)) in [(0.2, true), (0.4, true), (0.6, true), (0.5, false), (0.4, false)].into_iter().enumerate() {
            node.extra.last_signals = vec![None; 2 * n];
            node.extra.last_signals[0] = Some(Signal::Float(held));
            node.extra.last_signals[n] = Some(Signal::Vec2(glam::Vec2::new(held, if up { 1.0 } else { -1.0 })));
            let _ = ctx.run(egui::RawInput { time: Some(k as f64 * 0.02), ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let g = TwowayGeom::from_params(rect, &node);
                    paint_twoway_live(ui, ui.painter(), &g, NodeId(7), &node, (&pts, &[]), (&pts, &[]), None, "tw_test", |_| MULTI_COLORS[0]);
                    ids = Some((ui.id().with(("tw_test", NodeId(7), 0u32, 0u8)), ui.id().with(("tw_test", NodeId(7), 0u32, 1u8))));
                });
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (up_id, dn_id) = ids.expect("drawn");
        type Trail = std::collections::VecDeque<(f32, std::time::Instant)>;
        let up: Trail = ctx.data(|d| d.get_temp(up_id)).unwrap_or_default();
        let dn: Trail = ctx.data(|d| d.get_temp(dn_id)).unwrap_or_default();
        assert!(up.iter().filter(|(x, _)| !x.is_nan()).count() >= 2, "the Up lane's trail is still there: {up:?}");
        assert!(dn.iter().filter(|(x, _)| !x.is_nan()).count() >= 2, "and the Down lane has its own: {dn:?}");
    }

    // The Two-way graph mid-use, for looking at: up the Up lane, then back down the Down
    // lane, the trail of both still showing - once editing Up, once editing Down.
    #[test]
    #[ignore = "writes a picture, asserts nothing"]
    fn shoot_twoway_lanes() {
        let desc = flexinput_modules::all_modules()
            .into_iter()
            .map(|r| r.descriptor)
            .find(|d| d.id == "module.twoway_response_curve")
            .expect("registered");
        let ctx = egui::Context::default();
        crate::app::fonts::setup_fonts(&ctx);
        let mut shot = crate::canvas::shot::Shot::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(560.0, 280.0));
        let mut snarls: Vec<(Snarl<NodeData>, NodeId)> = ["up", "dn"].iter().map(|lane| {
            let mut snarl: Snarl<NodeData> = Snarl::new();
            let mut node = NodeData::from(&desc);
            node.params.insert("trail_ms".into(), serde_json::json!(2000));
            node.params.insert("active_lane".into(), serde_json::json!(lane));
            node.params.insert("points".into(), serde_json::json!([[0.0, 0.0], [0.5, 0.75], [1.0, 1.0]]));
            node.params.insert("points_dn".into(), serde_json::json!([[0.0, 0.0], [0.5, 0.25], [1.0, 1.0]]));
            let id = snarl.insert_node(egui::Pos2::ZERO, node);
            (snarl, id)
        }).collect();
        let n = snarls[0].0.get_node(snarls[0].1).map(curve_channels).unwrap_or(1);
        let path: Vec<(f32, bool)> = (0..=16).map(|k| (k as f32 / 16.0 * 0.85, true))
            .chain((0..=10).map(|k| (0.85 - k as f32 / 10.0 * 0.45, false)))
            .collect();
        let mut shapes = Vec::new();
        for (k, (held, up)) in path.iter().enumerate() {
            for (snarl, id) in &mut snarls {
                if let Some(node) = snarl.get_node_mut(*id) {
                    node.extra.last_signals = vec![None; 2 * n];
                    node.extra.last_signals[0] = Some(Signal::Float(*held));
                    node.extra.last_signals[n] = Some(Signal::Vec2(glam::Vec2::new(*held, if *up { 1.0 } else { -1.0 })));
                }
            }
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(k as f64 * 0.03), ..Default::default() };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    for (j, (snarl, id)) in snarls.iter_mut().enumerate() {
                        let frame = egui::Rect::from_min_size(egui::pos2(16.0 + j as f32 * 272.0, 16.0), egui::vec2(256.0, 248.0));
                        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(frame).id_salt(j));
                        render_twoway_curve_only(*id, &mut c, snarl, frame.size(), None);
                    }
                });
            });
            shot.absorb(&out.textures_delta);
            shapes = out.shapes;
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/module_shots/twoway_lanes.png");
        shot.save(&ctx, &shapes, screen, 1.0, &path).expect("the picture saves");
        println!("{}", path.display());
    }
}
