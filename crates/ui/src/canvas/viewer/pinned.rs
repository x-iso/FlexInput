//! Pinned-element rendering: the per-element dispatch, whole-module
//! wrappers, and the small per-element row renderers.

use super::*;

/// Dispatches to the appropriate per-element renderer for a pinned element,
/// wrapping the dispatch with content-size measurement: after the element
/// renders, its content size (normalized back to scale 1.0) is cached per pin
/// so the next frame's `apply_widget_scale` fits the ACTUAL content to the
/// container instead of a hard-coded estimate. This is what keeps row widgets
/// scaling coherently with their frame and never cropping out of it.
pub(crate) fn render_pinned_element(
    inner_id: egui_snarl::NodeId,
    module_id: &str,
    element_id: &str,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container_size: egui::Vec2,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    panic_shortcut: &crate::app::PanicShortcut,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    outer_snapshot: Option<&Snarl<NodeData>>,
    outer_id: NodeId,
    is_layout_mode: bool,
    graph_override: Option<crate::canvas::node::PinGraphOverride>,
    iv_style_override: Option<crate::canvas::node::IvStyleOverride>,
    menu_style_override: Option<crate::canvas::node::MenuStyleOverride>,
    pin_style: u8,
    look: &crate::canvas::node::WidgetLook,
) {
    // Stable identity for this pin's natural-size cache: (viewport, outer node,
    // inner node, element) — see `pin_ws_nat_key` for why the viewport.
    let ws_key = pin_ws_nat_key(ui.ctx(), outer_id.0, inner_id.0, element_id);
    ui.ctx().data_mut(|d| {
        d.insert_temp(pin_ws_key_scratch(), ws_key);
        // A card module pinned whole says again, as it draws, how tall it has to stay; a
        // pin that isn't one keeps no such floor from before.
        d.remove::<f32>(pin_min_body_h_id(ws_key));
    });
    // A Style 2 row fits any frame by itself (`pin_style2::fit`) and measures nothing; a
    // measurement left from when the same pin wore Style 1 would hold the frame to the old
    // row's proportions while it is resized (`clamp_pin_frame_to_content`).
    if pin_style == 2 && super::pin_style2::supported(module_id, element_id) {
        ui.ctx().data_mut(|d| d.remove::<egui::Vec2>(ws_key));
    }

    let pin_graph = graph_override.clone();
    // The module is drawn from inside its sub-patch: what layers change is found
    // by its path there (the tab canvas is the overlay's sentinel outer).
    let mut tint_path = super::glow::glow_parent_prefix(automap_parent);
    if outer_id.0 != usize::MAX {
        tint_path.push(outer_id.0);
    }
    let prefix = tint_path.clone();
    tint_path.push(inner_id.0);
    let ctx = ui.ctx().clone();
    // Its controls show what the layers on screen set.
    let shown = inner_snarl.get_node_mut(inner_id)
        .and_then(|n| crate::layers::show_layer_values(&ctx, &tint_path, n));
    let whole = crate::layers::whole_pin(module_id, element_id);
    crate::layers::with_pin_tint(&ctx, prefix, whole, || super::simple_bodies::with_text_cap(ui, look.text_max, |ui| {
        super::simple_bodies::with_label_size(ui, |ui| {
            super::simple_bodies::with_graph_labels(look.graph_labels, || {
                super::chrome::with_pin_graph(pin_graph.as_ref(), || {
                    render_pinned_element_impl(
                        inner_id, module_id, element_id, ui, inner_snarl, container_size,
                        live_signals, panic_shortcut, automap_parent, outer_snapshot,
                        outer_id, is_layout_mode, graph_override, iv_style_override,
                        menu_style_override, pin_style, look,
                    );
                });
            });
        });
    }));
    if let (Some(shown), Some(n)) = (shown, inner_snarl.get_node_mut(inner_id)) {
        crate::layers::hide_layer_values(&ctx, n, shown);
    }
    crate::layers::tint_pin(ui, &tint_path, element_id, ui.min_rect());

    // `applied` is only present when the renderer routed through
    // `apply_widget_scale` (row-style widgets). Graphs / whole-module pins
    // size themselves to the container and are skipped.
    let applied: Option<f32> = ui.ctx().data(|d| d.get_temp(pin_ws_applied_scratch()));
    let stretch: f32 = ui.ctx().data(|d| d.get_temp(pin_ws_flex_scratch())).unwrap_or(0.0);
    ui.ctx().data_mut(|d| {
        d.remove::<egui::Id>(pin_ws_key_scratch());
        d.remove::<f32>(pin_ws_applied_scratch());
        d.remove::<egui::Vec2>(pin_ws_resolved_scratch());
        d.remove::<f32>(pin_ws_flex_scratch());
    });
    if let Some(scale) = applied {
        let measured = ui.min_rect().size();
        if measured.x > 4.0 && measured.y > 4.0 && scale > 0.0 {
            // Normalize back to scale 1.0, with any flexible-element stretch
            // removed so the cache holds the row's MINIMUM width.
            let nat = egui::vec2((measured.x - stretch).max(1.0), measured.y) / scale;
            store_pin_natural(ui.ctx(), ws_key, container_size, nat);
        }
    }
}

/// A whole module pinned as a widget of its own size: its body laid out at the widget's
/// size, as a canvas lays it out at its frame's - it reflows as the widget is resized
/// rather than stretching - and cut at the widget's edges. Zoomed (`zoom`, see
/// [`crate::canvas::node::ExposedModule::zoom`]), it's laid out at the widget's size over the
/// zoom, on a layer of its own drawn - and clicked - that much smaller or larger.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_module_widget(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container_size: egui::Vec2,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    panic_shortcut: &crate::app::PanicShortcut,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    look: &crate::canvas::node::WidgetLook,
    is_layout_mode: bool,
) {
    let zoom = look.zoom;
    let Some(node) = inner_snarl.get_node(inner_id) else { return };
    let module_id = node.module_id.clone();
    let (n_in, n_out) = (node.inputs.len(), node.outputs.len());
    let inputs: Vec<egui_snarl::InPin> = (0..n_in).map(|i| inner_snarl.in_pin(InPinId { node: inner_id, input: i })).collect();
    let outputs: Vec<egui_snarl::OutPin> =
        (0..n_out).map(|o| inner_snarl.out_pin(egui_snarl::OutPinId { node: inner_id, output: o })).collect();
    let rect = egui::Rect::from_min_size(ui.max_rect().min, container_size);
    let range = crate::canvas::node::WIDGET_ZOOM;
    let zoom = if zoom.is_finite() { zoom.clamp(*range.start(), *range.end()) } else { 1.0 };
    // The body's own space - the widget's, or zoomed, a layer of its own laid out at the
    // widget's size over the zoom and mapped onto the widget, its input too. While the layout
    // is edited the body takes no input, and a layer of its own over the host's would take
    // the pointer from the layout's handles (egui looks no further than the topmost layer
    // covering it), so then it's drawn on the host's layer, only its shapes scaled (`visual`).
    let zoomed = (zoom - 1.0).abs() > 1e-3;
    let mut visual: Option<egui::emath::TSTransform> = None;
    let (mut body, body_rect) = if zoomed && is_layout_mode {
        let t = egui::emath::TSTransform::new(rect.min.to_vec2() * (1.0 - zoom), zoom);
        let body_rect = egui::Rect::from_min_size(rect.min, container_size / zoom);
        let mut body = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(body_rect)
                .layout(egui::Layout::top_down(egui::Align::Min))
                .id_salt(("fxi_module_widget", inner_id.0)),
        );
        let inv = t.inverse();
        let shown = ui.clip_rect().intersect(rect);
        body.set_clip_rect(egui::Rect::from_min_max(inv * shown.min, inv * shown.max));
        visual = Some(t);
        (body, body_rect)
    } else if zoomed {
        let layer = egui::LayerId::new(
            ui.layer_id().order,
            egui::Id::new(("fxi_module_widget_layer", pin_host_scope(ui), inner_id.0)),
        );
        let parent_to_global = ui.ctx().layer_transform_to_global(ui.layer_id()).unwrap_or(egui::emath::TSTransform::IDENTITY);
        let local = egui::emath::TSTransform::new(rect.min.to_vec2(), zoom);
        // Before the body draws, so what it publishes on the screen is where it is now.
        ui.ctx().set_transform_layer(layer, parent_to_global * local);
        ui.ctx().set_sublayer(ui.layer_id(), layer);
        let body_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, container_size / zoom);
        let mut body = ui.new_child(
            egui::UiBuilder::new()
                .layer_id(layer)
                .max_rect(body_rect)
                .layout(egui::Layout::top_down(egui::Align::Min))
                .id_salt(("fxi_module_widget", inner_id.0)),
        );
        let inv = local.inverse();
        let host_clip = ui.clip_rect();
        body.set_clip_rect(body_rect.intersect(egui::Rect::from_min_max(inv * host_clip.min, inv * host_clip.max)));
        (body, body_rect)
    } else {
        let mut body = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min))
                .id_salt(("fxi_module_widget", inner_id.0)),
        );
        body.set_clip_rect(body.clip_rect().intersect(rect));
        (body, rect)
    };
    let body_size = body_rect.size();
    let cx = super::BodyCtx {
        // Its own view: what a body keys by its view doesn't follow the canvas's copy.
        view_salt: egui::Id::new(("fxi_module_widget", inner_id.0)).value(),
        live_signals,
        panic_shortcut,
        automap_parent,
    };
    // The parts its body offers, for the pad to walk inside it.
    let collect_key = egui::Id::new(super::MODULE_PARTS_COLLECT_KEY);
    let outer_collect: Option<usize> = ui.ctx().data_mut(|d| {
        d.insert_temp(super::module_parts_collect_id(), Vec::<(String, egui::Rect)>::new());
        d.remove_temp::<Vec<egui::Rect>>(super::module_part_fields_pending_id());
        let was = d.get_temp(collect_key);
        d.insert_temp(collect_key, inner_id.0);
        was
    });
    // Laid out as a canvas lays the module out in a frame this size: the size a body is
    // handed is its surface's (a curve's graph, a note's page), and what it draws round that
    // - rows, a title - comes on top. So it's handed the widget less what it drew round its
    // surface last pass, which settles in a pass or two.
    let fit_id = ui.id().with("fxi_module_widget_round");
    let round: egui::Vec2 = ui.ctx().data(|d| d.get_temp(fit_id)).unwrap_or(egui::Vec2::ZERO);
    let given = (body_size - round).max(egui::vec2(40.0, 30.0)).min(body_size.max(egui::vec2(40.0, 30.0)));
    // What a body that places itself against its module's frame reads for it (a glyph, the
    // kit bodies' pills - which drew nothing without it): the widget, as the frame of the
    // widget's own view.
    ui.ctx().data_mut(|d| {
        let map = d.get_temp_mut_or_default::<super::NodeRectMap>(super::node_rects_id(cx.view_salt));
        let frame = body_rect.expand(super::module_icons::NODE_FRAME_MARGIN);
        map.insert(inner_id.0, [frame.min.x, frame.min.y, frame.width(), frame.height()]);
    });
    // The controls the body draws (egui keeps every widget of the pass), for the fields of a
    // part whose row doesn't say where they are.
    let layer = body.layer_id();
    let controls_before = ui.ctx().viewport(|v| v.this_pass.widgets.get_layer(layer).count());
    // The sections the pin leaves out or keeps open, for `curve_rows::section` while the body
    // draws, and a fresh list of the sections it has, for the Inspector.
    let rules = WidgetSectionRules {
        node: inner_id.0,
        module: module_id.clone(),
        hidden: look.hidden_sections.clone(),
        open: look.sections_open,
    };
    let outer_rules: Option<WidgetSectionRules> = ui.ctx().data_mut(|d| {
        d.insert_temp(widget_sections_seen_id(inner_id.0, &module_id), Vec::<(String, String)>::new());
        let was = d.get_temp(widget_section_rules_id());
        d.insert_temp(widget_section_rules_id(), rules);
        was
    });
    // While the layout is edited, a part of the body that has a layer of its own (a card
    // window) draws on the host's instead: see `widget_layout_id`.
    let outer_layout: Option<usize> = ui.ctx().data_mut(|d| {
        let was = d.get_temp(widget_layout_id());
        if is_layout_mode {
            d.insert_temp(widget_layout_id(), inner_id.0);
        } else {
            d.remove_temp::<usize>(widget_layout_id());
        }
        was
    });
    match visual {
        Some(t) => {
            body.with_visual_transform(t, |body| {
                super::show_module_body(
                    &cx, &module_id, inner_id, &inputs, &outputs, body, inner_snarl,
                    given.x, given.y, given.x,
                );
            });
        }
        None => {
            super::show_module_body(
                &cx, &module_id, inner_id, &inputs, &outputs, &mut body, inner_snarl,
                given.x, given.y, given.x,
            );
        }
    }
    ui.ctx().data_mut(|d| match outer_layout {
        Some(was) => d.insert_temp(widget_layout_id(), was),
        None => {
            d.remove_temp::<usize>(widget_layout_id());
        }
    });
    ui.ctx().data_mut(|d| match outer_rules {
        Some(was) => d.insert_temp(widget_section_rules_id(), was),
        None => {
            d.remove_temp::<WidgetSectionRules>(widget_section_rules_id());
        }
    });
    let controls: Vec<egui::Rect> = ui.ctx().viewport(|v| {
        v.this_pass.widgets.get_layer(layer).skip(controls_before)
            .filter(|w| w.enabled && (w.sense.senses_click() || w.sense.senses_drag()))
            .map(|w| w.rect)
            .collect()
    });
    let took = body.min_rect().size();
    let now_round = (took - given).max(egui::Vec2::ZERO);
    if (now_round - round).abs().max_elem() > 0.5 {
        ui.ctx().data_mut(|d| d.insert_temp(fit_id, now_round));
        ui.ctx().request_repaint();
    }
    let to_global = ui.ctx().layer_transform_to_global(layer).unwrap_or(egui::emath::TSTransform::IDENTITY)
        * visual.unwrap_or(egui::emath::TSTransform::IDENTITY);
    let parts: Vec<(String, egui::Rect)> = ui.ctx().data_mut(|d| {
        match outer_collect {
            Some(o) => d.insert_temp(collect_key, o),
            None => {
                d.remove_temp::<usize>(collect_key);
            }
        }
        d.remove_temp::<Vec<(String, egui::Rect)>>(super::module_parts_collect_id()).unwrap_or_default()
    });
    publish_part_fields(ui.ctx(), inner_id, &module_id, inner_snarl.get_node(inner_id), &parts, &controls, to_global);
    // Each part with its fields as this pass drew them, on the screen, stamped with the nav
    // pass: the pad walks them from the main window whichever viewport the widget is on (the
    // config overlay counts its own passes). The pad's stop is ringed by the host, as any
    // widget it's on is.
    let pass = ui.ctx().cumulative_pass_nr();
    let nav_pass = crate::widgets::nav_pass(ui.ctx());
    let viewport = ui.ctx().viewport_id();
    let published: Vec<super::ModulePart> = parts.iter().map(|(element, r)| {
        let id = egui::Id::new(("gp_nav_field_rects", inner_id.0, element.clone()));
        let fields = ui.ctx().data(|d| d.get_temp::<(u64, Vec<egui::Rect>)>(id))
            .filter(|(p, _)| *p == pass)
            .map(|(_, f)| f)
            .unwrap_or_default();
        super::ModulePart { element: element.clone(), rect: to_global * *r, fields }
    }).collect();
    ui.ctx().data_mut(|d| d.insert_temp(super::module_parts_id(inner_id.0, viewport), (nav_pass, published)));
    ui.allocate_rect(rect, egui::Sense::hover());
}

/// The fields of each part of a whole-module widget whose row didn't publish where they are:
/// the controls drawn inside the part (`controls`, on the widget's layer), in reading order -
/// rows top to bottom, each left to right - and only when there are as many as the pad walks
/// there (`element_fields`), so a row drawn some other way goes without a field ring rather
/// than gets the wrong one. On the screen (`to_global`), for the field ring and its label.
fn publish_part_fields(
    ctx: &egui::Context,
    inner_id: NodeId,
    module_id: &str,
    node: Option<&NodeData>,
    parts: &[(String, egui::Rect)],
    controls: &[egui::Rect],
    to_global: egui::emath::TSTransform,
) {
    let pass = ctx.cumulative_pass_nr();
    for (part, r) in parts {
        let id = egui::Id::new(("gp_nav_field_rects", inner_id.0, part.clone()));
        let published = ctx.data(|d| d.get_temp::<(u64, Vec<egui::Rect>)>(id)).is_some_and(|(p, _)| p == pass);
        if published {
            continue;
        }
        let want = crate::app::element_fields(module_id, part, node).len();
        if want == 0 {
            continue;
        }
        // A control no bigger than the part, its middle in it (a part with one field is often
        // all control); one drawn over another counts once. Anything else in the part - a
        // background that takes drags - makes one too many, and nothing is published.
        let mut inside: Vec<egui::Rect> = Vec::new();
        for c in controls {
            if r.contains(c.center()) && c.area() <= r.area() * 1.05 && !inside.iter().any(|i| i.center().distance(c.center()) < 1.0) {
                inside.push(*c);
            }
        }
        if let Some(fields) = reading_order(inside).filter(|f| f.len() == want) {
            let fields: Vec<egui::Rect> = fields.into_iter().map(|f| to_global * f).collect();
            ctx.data_mut(|d| d.insert_temp(id, (pass, fields)));
        }
    }
}

/// `rects` in reading order: in rows - ones whose middles are within half the shorter's
/// height of each other - top to bottom, each left to right. `None` for none.
fn reading_order(mut rects: Vec<egui::Rect>) -> Option<Vec<egui::Rect>> {
    if rects.is_empty() {
        return None;
    }
    rects.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
    let mut rows: Vec<Vec<egui::Rect>> = Vec::new();
    for r in rects {
        match rows.last_mut() {
            Some(row) if row.iter().any(|o| (o.center().y - r.center().y).abs() <= 0.5 * o.height().min(r.height())) => row.push(r),
            _ => rows.push(vec![r]),
        }
    }
    Some(rows.into_iter().flat_map(|mut row| {
        row.sort_by(|a, b| a.center().x.total_cmp(&b.center().x));
        row
    }).collect())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_pinned_element_impl(
    inner_id: egui_snarl::NodeId,
    module_id: &str,
    element_id: &str,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container_size: egui::Vec2,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    panic_shortcut: &crate::app::PanicShortcut,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    outer_snapshot: Option<&Snarl<NodeData>>,
    outer_id: NodeId,
    is_layout_mode: bool,
    graph_override: Option<crate::canvas::node::PinGraphOverride>,
    iv_style_override: Option<crate::canvas::node::IvStyleOverride>,
    menu_style_override: Option<crate::canvas::node::MenuStyleOverride>,
    pin_style: u8,
    look: &crate::canvas::node::WidgetLook,
) {
    let cap_w = container_size.x.max(20.0);
    // Whole-module pinned renderers manage their own width/clip; don't cap
    // ahead of them.
    let is_whole_module = element_id == "whole_module";
    if !is_whole_module {
        ui.set_max_width(cap_w);
    }

    // ── Per-element renderers ────────────────────────────────────────────────
    // Build a parent frame describing THIS subpatch's boundary so the inner
    // module body can walk through its inlet → outer wire → device source.
    // Only meaningful for whole-module pins (other renderers don't read
    // upstream wiring); built lazily from `outer_snapshot` to avoid carrying
    // unused references when no whole-module pin is present.
    let bridged_parent_holder: Option<AutomapGlowParent<'_>> = match outer_snapshot {
        Some(outer_snarl) => Some(AutomapGlowParent {
            snarl: outer_snarl,
            subpatch_node_id: outer_id,
            prev: automap_parent,
        }),
        None => None,
    };
    let bridged_parent = bridged_parent_holder.as_ref();

    // Per-pin graph color override (Response Curve / Oscilloscope / Vectorscope).
    // Extracted from the already-cloned items vec at the call site and passed
    // directly, so we don't need an outer snarl snapshot for this path.
    let graph_ov_ref = graph_override.as_ref();

    // Record which element of this inner node is currently being rendered, so
    // `publish_nav_field_rects` (called from inside the row renderers, which only
    // receive `inner_id`) can key its rects by (inner, element). Without this,
    // every row of a multi-element module (gyro, curve, …) would publish to the
    // same inner-id key and the focused-field glow would land on whichever row
    // painted last — not the one being edited.
    ui.ctx().data_mut(|d| d.insert_temp(
        egui::Id::new(("gp_nav_cur_element", inner_id.0)), element_id.to_string()));

    // An AutoMap curve pins as the plain curve it runs (same elements, same
    // renderers).
    let alias = inner_snarl.get_node(inner_id)
        .filter(|n| is_automap_curve(&n.module_id))
        .map(|n| curve_ui_module_id(n).to_string());
    let module_id = alias.as_deref().unwrap_or(module_id);
    match (module_id, element_id) {
        // The module's own look, for a pin set to it.
        _ if pin_style == 2 && super::pin_style2::supported(module_id, element_id) => {
            super::pin_style2::render_live(inner_id, module_id, element_id, ui, inner_snarl, container_size, live_signals, bridged_parent);
        }
        ("module.remapper", "whole_module") => {
            render_remapper_whole_module(
                inner_id, ui, inner_snarl, container_size,
                live_signals, panic_shortcut, bridged_parent, is_layout_mode,
            );
            return;
        }
        ("module.map_action", "whole_module") => {
            render_map_action_whole_module(
                inner_id, ui, inner_snarl, container_size,
                live_signals, panic_shortcut, bridged_parent, is_layout_mode,
            );
            return;
        }
        ("module.automap_combiner", "whole_module") => {
            render_combiner_whole_module(
                inner_id, ui, inner_snarl, container_size,
                live_signals, panic_shortcut, bridged_parent, is_layout_mode,
            );
            return;
        }
        ("module.network_send", "whole_module") => {
            render_net_whole_module(
                true, inner_id, ui, inner_snarl, container_size,
                live_signals, panic_shortcut, bridged_parent, is_layout_mode,
            );
            return;
        }
        ("module.network_recv", "whole_module") => {
            render_net_whole_module(
                false, inner_id, ui, inner_snarl, container_size,
                live_signals, panic_shortcut, bridged_parent, is_layout_mode,
            );
            return;
        }
        // Any other module pinned whole (or by the old "default", which meant the same).
        (_, "whole_module" | "default") => {
            render_module_widget(inner_id, ui, inner_snarl, container_size, live_signals, panic_shortcut, bridged_parent, look, is_layout_mode);
            return;
        }
        // Input Viewer board: whole-container render, letterboxed to the
        // board's fixed aspect. Pure display — no interaction when pinned.
        ("module.input_viewer", "viewer") => {
            let (rect, _) = ui.allocate_exact_size(container_size, egui::Sense::hover());
            let board = crate::canvas::input_viewer::letterbox(rect);
            let skin_param = inner_snarl.get_node(inner_id)
                .and_then(|n| n.params.get("skin").and_then(|v| v.as_str()))
                .unwrap_or("auto").to_string();
            let skin = remapper_resolve_skin(inner_snarl, inner_id, &skin_param, bridged_parent);
            let dev = remapper_upstream_device_id(inner_snarl, inner_id, 0, bridged_parent);
            let style = crate::canvas::input_viewer::IvStyle::from_override(iv_style_override.as_ref());
            crate::canvas::input_viewer::paint_viewer_board(
                ui, board, inner_id.0, dev.as_deref(), skin, &style, live_signals,
            );
            return;
        }
        // 3D controller viewer: whole-container render, cropped/tinted per its
        // style override. Pure display — orientation from its Vec4 input mirror.
        ("display.controller3d", "viewer") => {
            let (rect, _) = ui.allocate_exact_size(container_size, egui::Sense::hover());
            let override_name = inner_snarl.get_node(inner_id)
                .and_then(|n| n.params.get("model").and_then(|v| v.as_str()))
                .unwrap_or("").to_string();
            let traced = inner_snarl.in_pin(InPinId { node: inner_id, input: 0 })
                .remotes.first().copied()
                .map(|src| controller3d_physical_devices(inner_snarl, src, bridged_parent))
                .unwrap_or_default();
            let (devs, deadzone) = controller3d_devices_and_deadzone(traced);
            let dev_id = devs.first().cloned();
            // Model: the pin's own choice wins (`Some("")` = force auto-detect),
            // else follow the module's param, else auto-detect.
            let pin_model = iv_style_override.as_ref().and_then(|o| o.c3d_model.clone());
            let auto_resolve = || crate::model::model_for_devices(&devs)
                .unwrap_or_else(crate::model::default_model);
            let resolved = match pin_model {
                Some(m) if !m.is_empty() => m,
                Some(_) => auto_resolve(),
                None if !override_name.is_empty() && override_name != "auto" => override_name,
                None => auto_resolve(),
            };
            // The node body's three tiers, same order: the Orientation pin
            // (index 1) overrides; else a 3DOF to 2D feeding the Device bus, read
            // off that output's mirror (`last_out[5]`) - the pose it publishes for
            // the bus and draws in its own preview, so the pinned view arrives with
            // no extra wire, exactly as the node's does; else a plain device's fused
            // pose on the live bus pin `orientation` (a Joy-Con 2 publishes one).
            //
            // All three are canonical, so all go through the same conversion.
            // ⛔ This renderer used to normalise and draw the canonical quaternion
            // unchanged, so a pinned 3D view and the node it was pinned from
            // disagreed about which way the controller was pointing.
            let quat_from = |v: glam::Vec4| -> Option<glam::Quat> {
                let q = glam::Quat::from_xyzw(v.x, v.y, v.z, v.w);
                (q.length_squared() > 1e-6).then(|| to_view_basis(q.normalize()))
            };
            let orientation = inner_snarl.get_node(inner_id)
                .and_then(|n| n.extra.last_signals.get(1).copied().flatten())
                .and_then(|s| match s {
                    Signal::Vec4(v) => Some(v),
                    _ => None,
                })
                .and_then(quat_from)
                .or_else(|| {
                    inner_snarl
                        .in_pin(InPinId { node: inner_id, input: 0 })
                        .remotes
                        .first()
                        .copied()
                        .and_then(|src| controller3d_3dof_node(inner_snarl, src, bridged_parent))
                        .and_then(|dof| inner_snarl.get_node(dof))
                        .and_then(|n| n.extra.last_out.get(5).copied().flatten())
                        .and_then(|s| match s {
                            Signal::Vec4(v) => Some(v),
                            _ => None,
                        })
                        .and_then(quat_from)
                })
                .or_else(|| {
                    dev_id.as_ref().and_then(|dev| {
                        live_signals
                            .get(&(dev.to_string(), "orientation".to_string()))
                            .and_then(|s| match s {
                                Signal::Vec4(v) => Some(*v),
                                _ => None,
                            })
                    })
                    .and_then(quat_from)
                });
            // The motion cue needs a pose to turn the accelerometer into world
            // axes; an auto-fed one (tiers 2 and 3) counts as wired, as in the body.
            let wired_orientation = orientation;
            let orientation = orientation.unwrap_or(glam::Quat::IDENTITY);
            // Colours/model are the PIN's own style override (edited directly
            // by the inspector strip — no snarl writes, no temp channels; a
            // pinned instance can never hijack the module's own state, and the
            // module's shared scheme shows through wherever the pin doesn't
            // override).
            let pin_mats = iv_style_override.as_ref().and_then(|o| o.c3d_materials.clone());
            // Publish the NODE-base colours (shared scheme, no pin override)
            // for the inspector strip — each strip applies its OWN pin's
            // `c3d_materials` on top, so two pins of the same node never fight
            // over this key.
            let cur_rgb = controller3d_scheme_rgb(inner_snarl, inner_id, &resolved);
            // The node's X-ray colour map too, so a pin's editor can show the
            // colour a group falls back to (the module's, and with nothing set
            // anywhere the highlight turned by the input's class).
            let xray_map = c3d_xray_colors_map(inner_snarl, inner_id);
            // The finishes the module's renderer draws with, so this pin's
            // material window can say what a group falls back to and reset to
            // that rather than to the program's stock plastic.
            let fin_pub = c3d_node_finishes(inner_snarl, inner_id, &resolved);
            ui.ctx().data_mut(|d| {
                d.insert_temp(
                    egui::Id::new(("c3d_pub", inner_id.0)),
                    (resolved.clone(), cur_rgb, xray_map, fin_pub),
                )
            });

            let (bg, outline, outline_w, accent) =
                controller3d_style(iv_style_override.as_ref(), c3d_body_accent(inner_snarl, inner_id));
            let (scheme, mut alpha, mut cam_pitch) =
                controller3d_scheme_with(inner_snarl, inner_id, &resolved, pin_mats.as_ref());
            let mut tailoff = inner_snarl
                .get_node(inner_id)
                .and_then(|n| n.params.get("highlight_tailoff").and_then(|v| v.as_f64()))
                .unwrap_or(0.25) as f32;
            // Per-pin display overrides (view angle / opacity / fade /
            // composite) — each falls back to the module's own params (or
            // fully-opaque for composite) when unset.
            let mut composite = 1.0f32;
            if let Some(o) = iv_style_override.as_ref() {
                if let Some(p) = o.c3d_pitch {
                    cam_pitch = p.to_radians();
                }
                if let Some(a) = o.c3d_alpha {
                    alpha = a.clamp(0.0, 1.0);
                }
                if let Some(f) = o.c3d_fade {
                    tailoff = f;
                }
                if let Some(c) = o.c3d_composite {
                    composite = c.clamp(0.0, 1.0);
                }
            }
            // The trigger exponent and the calibrated-inputs switch, each falling
            // back to the module's param when the pin sets nothing.
            let ov_trigger_gamma = iv_style_override
                .as_ref()
                .and_then(|o| o.c3d_trigger_gamma)
                .unwrap_or_else(|| c3d_trigger_gamma(inner_snarl, inner_id));
            let ov_calibrated = iv_style_override
                .as_ref()
                .and_then(|o| o.c3d_calibrated)
                .unwrap_or_else(|| c3d_calibrated(inner_snarl, inner_id));
            let ctx = ui.ctx().clone();
            // The pin's accent alpha is its highlight's opacity cap; the colour
            // alone (0..1 RGB) goes to `controller3d_live`.
            let accent_rgb = [accent[0] as f32 / 255.0, accent[1] as f32 / 255.0, accent[2] as f32 / 255.0];
            let mut live = controller3d_live(
                live_signals, &devs, &ctx, inner_id.0, tailoff, accent_rgb, deadzone,
                c3d_capacitive_glow(inner_snarl, inner_id),
                ov_trigger_gamma,
                ov_calibrated, &pad_cals_now(&ctx),
            );
            live.highlight_alpha = accent[3] as f32 / 255.0;
            // Pinned copies live in a different host from the canvas node, so
            // the inner id alone can collide with it; the high bit keeps the two
            // namespaces apart.
            let instance = inner_id.0 as u64 | 1 << 63;
            live.offset = c3d_motion_offset(
                &ctx, instance, live_signals, dev_id.as_deref(), wired_orientation,
                c3d_motion_amount(inner_snarl, inner_id),
            );
            // This pin's own X-ray setting, else the module's.
            live.xray_visible = iv_style_override.as_ref().and_then(|o| o.c3d_xray)
                .or_else(|| c3d_xray_visible(inner_snarl, inner_id));
            live.xray_style = iv_style_override.as_ref()
                .and_then(|o| o.c3d_xray_style)
                .and_then(|v| crate::model::XrayStyle::ALL.into_iter().find(|s| s.param() == v as f64))
                .unwrap_or_else(|| c3d_xray_style(inner_snarl, inner_id));
            // Per-group X-ray colours: this pin's map OVER the module's, group by
            // group (the same shape as `c3d_materials`), so a pin that tints one
            // button keeps the module's colours for the rest. Then the "use them
            // on the visible side too" switch and the opacity range.
            live.xray_colors = {
                let mut map = c3d_xray_colors_map(inner_snarl, inner_id);
                if let Some(o) = iv_style_override.as_ref().and_then(|o| o.c3d_xray_colors.as_ref()) {
                    for (k, v) in o {
                        map.insert(k.clone(), v.clone());
                    }
                }
                crate::model::material::xray_colors_from_map(&map)
            };
            live.xray_colors_on_visible = iv_style_override.as_ref()
                .and_then(|o| o.c3d_xray_colors_visible)
                .unwrap_or_else(|| c3d_xray_colors_visible(inner_snarl, inner_id));
            live.xray_opacity = match iv_style_override.as_ref().and_then(|o| o.c3d_xray_opacity) {
                Some([lo, hi]) => crate::model::XrayOpacity { min: lo, max: hi },
                None => c3d_xray_opacity(inner_snarl, inner_id),
            };
            // The module's light, finish and artwork settings. Not per-pin (yet):
            // a pinned copy is the same pad lit the same way, which is what makes
            // the two read as one thing.
            c3d_apply_look(&mut live, inner_snarl, inner_id, &resolved);
            // A pin's own material map carries finish overrides too, so this copy
            // can be glossier than the module, or print marks the module left
            // off — the same `"<group>@finish"` entries the module's editor writes.
            if let Some(m) = iv_style_override.as_ref().and_then(|o| o.c3d_materials.as_ref()) {
                c3d_apply_finishes(&mut live.finish, m);
            }
            live.fx_time = c3d_fx_time(&ctx);
            render_controller3d_core(
                ui, instance, rect, &resolved, orientation, bg, outline,
                outline_w, scheme, alpha, cam_pitch, live, composite,
            );
            return;
        }
        // Touch Zones pad(s): whole-container render, move-only dividers + live
        // dots. Ports mode exposes no add/remove (that needs advanced wiring).
        // The Virtual Menu's field/cards share the same param schema and route
        // through the same pinned renderers.
        ("module.touch_zones", "field") | ("module.menu", "field") => {
            render_touch_zones_pinned(
                inner_id, ui, inner_snarl, container_size, live_signals,
                bridged_parent, menu_style_override.as_ref(), is_layout_mode,
            );
            return;
        }
        ("module.menu", "options") => {
            crate::canvas::menu_body::render_menu_options_pinned(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Area Mapper: the field (whole-container, editable like the body), its
        // option and border-settings rows, and its cards (the shared card
        // list's whole-module renderer, as Touch Zones and the menu use).
        // Gyro to Stick Rotation: the live circle (whole-container) and its
        // settings rows.
        // 3DOF to 2D's preview: the sphere the pose projects onto, filling the frame.
        ("processing.gyro_3dof", "preview") => {
            super::gyro_body::render_gyro_preview_pinned(
                inner_id, ui, inner_snarl, container_size, bridged_parent, iv_style_override.as_ref());
            return;
        }
        ("module.stick_rotation", "field") => {
            let _ = render_stick_rotation_field(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.stick_rotation", "options") => {
            render_stick_rotation_options_pinned(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.stick_rotation", "takeover") => {
            render_stick_rotation_takeover_pinned(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.stick_rotation", "hold") => {
            render_stick_rotation_hold_pinned(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.stick_rotation", "sens") => {
            render_stick_rotation_sens_pinned(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.stick_rotation", "deadzone") => {
            render_dragvalue_param(inner_id, ui, inner_snarl, container_size,
                "Deadzone", flexinput_engine::eval::STICK_ROT_DEADZONE_PARAM,
                flexinput_engine::eval::STICK_ROT_DEADZONE_DEFAULT, 0.005, 0.0..=0.95, Some(2));
            return;
        }
        ("module.stick_rotation", "stabilise") => {
            render_dragvalue_param(inner_id, ui, inner_snarl, container_size,
                "Stabilise ms", flexinput_engine::eval::STICK_ROT_SMOOTH_PARAM, 0.0, 1.0, 0.0..=500.0, Some(0));
            return;
        }
        ("module.area_mapper", "field") => {
            crate::canvas::area_body::render_area_field_pinned(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.area_mapper", "options") => {
            crate::canvas::area_body::render_area_options_pinned(
                inner_id, ui, inner_snarl, container_size, live_signals, bridged_parent);
            return;
        }
        ("module.area_mapper", "layers") => {
            crate::canvas::area_body::render_area_layers_pinned(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.area_mapper", "press") => {
            crate::canvas::area_body::render_area_press_pinned(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // The analog mode and the selected cell came after the rows had two looks: they
        // have the one, whichever the pin says.
        ("module.area_mapper", "analog" | "cell") => {
            super::pin_style2::render_live(inner_id, module_id, element_id, ui, inner_snarl, container_size, live_signals, bridged_parent);
            return;
        }
        ("module.area_mapper", "border") => {
            crate::canvas::area_body::render_area_border_pinned(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.area_mapper", "cards") => {
            render_touch_zone_cards_whole_module(
                inner_id, ui, inner_snarl, container_size,
                live_signals, panic_shortcut, bridged_parent, is_layout_mode,
            );
            return;
        }
        ("module.menu", "cards") => {
            render_touch_zone_cards_whole_module(
                inner_id, ui, inner_snarl, container_size,
                live_signals, panic_shortcut, bridged_parent, is_layout_mode,
            );
            return;
        }
        ("module.touch_zones", "cards") => {
            // Mapping-mode card list as a standalone pinnable widget — routed
            // through the shared whole-module renderer (scale + scroll + clip +
            // interaction) so it behaves exactly like the Remapper's pin.
            render_touch_zone_cards_whole_module(
                inner_id, ui, inner_snarl, container_size,
                live_signals, panic_shortcut, bridged_parent, is_layout_mode,
            );
            return;
        }
        // Knob slider: scaled-up slider taking the full container width.
        ("module.knob", "value") => {
            render_knob_value(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Constant: just the dragvalue, no other UI clutter.
        ("module.constant", "value") => {
            render_constant_value(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // RWS Aim: the calibrated scale + the RWS multiplier as editable boxes
        // (pinnable to the config overlay for live calibration).
        ("processing.rws", "scale") => {
            render_rws_scale(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("processing.rws", "rws") => {
            render_dragvalue_param(inner_id, ui, inner_snarl, container_size,
                "RWS", "rws", 1.0, 0.01, 0.01..=50.0, Some(3));
            return;
        }
        ("processing.rws", "stick_dps") => {
            render_dragvalue_param(inner_id, ui, inner_snarl, container_size,
                "Stick °/s", "stick_out_dps", 360.0, 5.0, 1.0..=100_000.0, Some(0));
            return;
        }
        ("processing.rws", "gyro_scale") => {
            render_dragvalue_param(inner_id, ui, inner_snarl, container_size,
                "Gyro scale", "gyro_scale", 1.0, 0.005, 0.0..=1000.0, Some(3));
            return;
        }
        ("processing.rws", "vh") => {
            render_rws_vh(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Measure-based auto-calibration (turn 180°/360° → back-solve Scale).
        // Real World Calibration: one button that starts the guided calibration.
        ("processing.rws", "rws_cal") | ("module.jsm", "rws_cal") => {
            render_rws_cal_widget(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("processing.rws", "measure") => {
            render_rws_measure(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Ruler style (BG opacity / tick spacing / labels).
        ("processing.rws", "style") => {
            render_rws_style(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Flick stick (enable / deadzone / smoothing).
        ("processing.rws", "flick") => {
            render_rws_flick(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Flick options (stabilise / forward deadzone / where the flick goes).
        ("processing.rws", "flick_opts") => {
            render_rws_flick_opts(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Speed gate between Stick aim and the flick.
        ("processing.rws", "flick_speed") => {
            render_rws_flick_speed(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // The flick rows grouped round the flick circle came after the rows had two
        // looks: they have the one, whichever the pin says.
        ("processing.rws", "flick_zone" | "flick_aim" | "flick_feel" | "flick_route") => {
            super::pin_style2::render_live(inner_id, module_id, element_id, ui, inner_snarl, container_size, live_signals, bridged_parent);
            return;
        }
        // The flick circle: the stick live on its zones. Sizes itself to the container.
        ("processing.rws", "flick_view") => {
            let _ = render_rws_flick_view(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Source stick suppression (None / Left / Right / Both).
        ("processing.rws", "suppress") => {
            render_rws_suppress(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Calibration viewport: scrolling degree ruler + editable centre Scale
        // box. Whole-container display (sizes itself; no widget-scale cache).
        ("processing.rws", "field") => {
            let _ = render_rws_field(inner_id, ui, inner_snarl, container_size, true);
            return;
        }
        // Dropdown: just the ComboBox, sized to the pinned container.
        ("module.dropdown", "selection") => {
            render_dropdown_selection(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Switch: just the toggle. Reads per-pin color overrides (fill /
        // outline / text per state) from the outer snapshot if present.
        ("module.switch", "toggle") => {
            render_switch_toggle(inner_id, ui, inner_snarl, container_size, outer_snapshot, outer_id);
            return;
        }
        // Text label: scaled (width) + cropped (height) with scroll, mirroring
        // Remapper's pin behavior. Per-pin color override is read inside the
        // renderer from `outer_snapshot`'s exposed_modules.
        ("module.label", "text") => {
            render_label_text_pinned_scroll(
                inner_id, ui, inner_snarl, container_size,
                outer_snapshot, outer_id, is_layout_mode,
            );
            return;
        }
        // JSM Config: the editor itself, so a config can be read and edited
        // from the config overlay.
        ("module.jsm", "editor") => {
            show_jsm_body_sized(
                inner_id, ui, inner_snarl, container_size, live_signals, bridged_parent,
                graph_ov_ref,
            );
            return;
        }
        // The sensitivity curve, and one slider per numeric setting — so a tuning
        // session can live in the overlay with the editor left on the canvas.
        ("module.jsm", "curve") => {
            super::jsm::show_jsm_curve_sized(
                inner_id, ui, inner_snarl, container_size, live_signals, bridged_parent,
                graph_ov_ref,
            );
            return;
        }
        // "Calibrate RWC" on its own. Named "measure" to match RWS Aim's, because
        // the config overlay's sweep handling keys on the element name.
        ("module.jsm", "measure") => {
            super::jsm::show_jsm_measure_sized(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // The stick the gyro turns (`GYRO_OUTPUT = *_ROTATION`), live. Says so
        // rather than going blank when the config no longer turns one.
        ("module.jsm", "rotation") => {
            let text = inner_snarl.get_node(inner_id).map(super::jsm_active_text).unwrap_or_default();
            let cfg = flexinput_engine::eval::jsm_compile(&text, &[]);
            if render_jsm_rotation(inner_id, ui, inner_snarl, &cfg, container_size).is_none() {
                ui.label(egui::RichText::new("GYRO_OUTPUT turns no stick").small().weak());
            }
            return;
        }
        ("module.jsm", k) if super::jsm_widgets::knob_name_of(k).is_some() => {
            let name = super::jsm_widgets::knob_name_of(k).unwrap_or_default().to_string();
            super::jsm::show_jsm_knob_sized(
                inner_id, ui, inner_snarl, container_size, &name, graph_ov_ref,
            );
            return;
        }
        ("module.svg", "image") => {
            show_svg_body_sized(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Gyro 3DOF — pinable rows.
        // Legacy "mode" stays mapped to the new pointer-mode renderer so
        // patches saved before the split keep their pin working.
        ("processing.gyro_3dof", "mode") |
        ("processing.gyro_3dof", "pointer_mode") => {
            render_gyro_mode_row(inner_id, ui, inner_snarl, container_size, "pointer");
            return;
        }
        ("processing.gyro_3dof", "steering_mode") => {
            render_gyro_mode_row(inner_id, ui, inner_snarl, container_size, "steering");
            return;
        }
        ("processing.gyro_3dof", "steering_opts") => {
            render_gyro_steering_opts_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("processing.gyro_3dof", "lean_threshold") => {
            render_gyro_lean_threshold_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("processing.gyro_3dof", "roll_mix") => {
            render_gyro_roll_mix_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("processing.gyro_3dof", "hold_offset") => {
            render_gyro_hold_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("processing.gyro_3dof", "edge_turn") => {
            render_gyro_edge_rows(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("processing.gyro_3dof", "orient_source") => {
            render_gyro_orient_source_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("processing.gyro_3dof", "gyro_invert") => {
            render_gyro_invert_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("processing.gyro_3dof", "accel_invert") => {
            render_accel_invert_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("processing.gyro_3dof", "lean_left") => {
            render_gyro_lean_section_pin(
                inner_id, ui, inner_snarl, container_size, "left",
                live_signals, panic_shortcut, bridged_parent, is_layout_mode,
            );
            return;
        }
        ("processing.gyro_3dof", "lean_right") => {
            render_gyro_lean_section_pin(
                inner_id, ui, inner_snarl, container_size, "right",
                live_signals, panic_shortcut, bridged_parent, is_layout_mode,
            );
            return;
        }
        // Response curve graphs (regular and Vec): render only the curve
        // canvas, no surrounding sliders.
        ("module.response_curve", "curve") => {
            render_response_curve_only(inner_id, ui, inner_snarl, container_size, false, graph_ov_ref);
            return;
        }
        ("module.vec_response_curve", "curve") => {
            render_response_curve_only(inner_id, ui, inner_snarl, container_size, true, graph_ov_ref);
            return;
        }
        ("module.response_curve", "scale_row") => {
            render_response_curve_scale_row(inner_id, ui, inner_snarl, container_size, false);
            return;
        }
        ("module.response_curve", "range_row") => {
            render_response_curve_range_row(inner_id, ui, inner_snarl, container_size, false);
            return;
        }
        ("module.response_curve", "grid_row") => {
            render_response_curve_grid_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.response_curve", "grid_options_row") => {
            render_response_curve_grid_options_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.vec_response_curve", "scale_row") => {
            render_response_curve_scale_row(inner_id, ui, inner_snarl, container_size, true);
            return;
        }
        ("module.vec_response_curve", "range_row") => {
            render_response_curve_range_row(inner_id, ui, inner_snarl, container_size, true);
            return;
        }
        ("module.vec_response_curve", "grid_row") => {
            render_response_curve_grid_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.vec_response_curve", "grid_options_row") => {
            render_response_curve_grid_options_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Vec Reshaper — each element renders as its own scaled widget.
        ("module.vec_reshape", "pad") => {
            render_vec_reshape_pad(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.vec_reshape", "curve") => {
            render_vec_reshape_curve(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.vec_reshape", "target_row") => {
            render_vec_reshape_target_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.vec_reshape", "options_row") => {
            render_vec_reshape_options_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.vec_reshape", "range_row") => {
            render_vec_reshape_range_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.vec_reshape", "grid_row") => {
            render_vec_reshape_grid_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.vec_reshape", "preset_row") => {
            render_vec_reshape_preset_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Two-way Response Curve
        ("module.twoway_response_curve", "curve") => {
            render_twoway_curve_only(inner_id, ui, inner_snarl, container_size, graph_ov_ref);
            return;
        }
        ("module.twoway_response_curve", "scale_row") => {
            render_response_curve_scale_row(inner_id, ui, inner_snarl, container_size, false);
            return;
        }
        ("module.twoway_response_curve", "range_row") => {
            render_response_curve_range_row(inner_id, ui, inner_snarl, container_size, false);
            return;
        }
        ("module.twoway_response_curve", "grid_row") => {
            render_response_curve_grid_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.twoway_response_curve", "grid_options_row") => {
            render_response_curve_grid_options_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.twoway_response_curve", "hyst_row") => {
            render_twoway_hyst_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.twoway_response_curve", "interp_row") => {
            render_twoway_interp_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.twoway_response_curve", "lane_toggle") => {
            render_twoway_lane_toggle(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Average / Delay / DC Filter — bare DragValue rows.
        ("module.average", "samples") => {
            render_dragvalue_param(inner_id, ui, inner_snarl, container_size,
                "Window ms", "window_ms", 5.0, 0.5, 0.5..=5_000.0, Some(1));
            return;
        }
        ("module.average", "spike_mad") => {
            render_dragvalue_param(inner_id, ui, inner_snarl, container_size,
                "Spike MAD", "spike_mad", 0.0, 0.1, 0.0..=20.0, Some(1));
            return;
        }
        ("module.delay", "ms") => {
            render_dragvalue_param(inner_id, ui, inner_snarl, container_size,
                "ms", "delay_ms", 100.0, 1.0, 0.0..=60_000.0, None);
            return;
        }
        ("module.dc_filter", "window_ms") => {
            render_dragvalue_param(inner_id, ui, inner_snarl, container_size,
                "Window ms", "window_ms", 500.0, 10.0, 10.0..=60_000.0, None);
            return;
        }
        ("module.dc_filter", "decay_ms") => {
            render_dragvalue_param(inner_id, ui, inner_snarl, container_size,
                "Decay ms", "decay_ms", 200.0, 10.0, 10.0..=60_000.0, None);
            return;
        }
        // Counter — per-row.
        ("logic.counter", "mode")       => { render_counter_mode(inner_id, ui, inner_snarl, container_size); return; }
        ("logic.counter", "range_mode") => { render_counter_range_mode(inner_id, ui, inner_snarl, container_size); return; }
        ("logic.counter", "step")       => { render_counter_step(inner_id, ui, inner_snarl, container_size); return; }
        ("logic.counter", "min_max")    => { render_counter_min_max(inner_id, ui, inner_snarl, container_size); return; }
        // Logic Delay — mode + time.
        ("logic.delay", "mode") => { render_logic_delay_mode(inner_id, ui, inner_snarl, container_size); return; }
        ("logic.delay", "time") => { render_logic_delay_time(inner_id, ui, inner_snarl, container_size); return; }
        ("module.sample_hold", "mode") => { render_sample_hold_mode(inner_id, ui, inner_snarl, container_size); return; }
        ("logic.has_changed", "hysteresis") => { render_has_changed_hysteresis(inner_id, ui, inner_snarl, container_size); return; }
        // Inverse — unipolar toggle + max box.
        ("math.negate", "unipolar") => { render_inverse_unipolar(inner_id, ui, inner_snarl, container_size); return; }
        // Quantize — grid factor + rounding mode.
        ("math.quantize", "factor") => { render_quantize_factor(inner_id, ui, inner_snarl, container_size); return; }
        ("math.quantize", "mode")   => { render_quantize_mode(inner_id, ui, inner_snarl, container_size); return; }
        // Vec to Deflection — angle unit.
        ("module.vec_to_deflection", "angle_unit") => {
            render_deflection_angle_unit(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Oscillator — per-row + bare preview.
        ("generator.oscillator", "shape")   => { render_oscillator_shape(inner_id, ui, inner_snarl, container_size); return; }
        ("generator.oscillator", "freq")    => { render_oscillator_freq(inner_id, ui, inner_snarl, container_size);  return; }
        ("generator.oscillator", "phase")   => { render_oscillator_phase(inner_id, ui, inner_snarl, container_size); return; }
        ("generator.oscillator", "preview") => {
            render_oscillator_preview(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Envelope Generator — per-row.
        ("generator.envelope", "curve") => {
            render_envelope_curve_only(inner_id, ui, inner_snarl, container_size, graph_ov_ref);
            return;
        }
        ("generator.envelope", "time_row") => {
            render_envelope_time_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("generator.envelope", "mode_row") => {
            render_envelope_mode_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("generator.envelope", "sustain_row") => {
            render_envelope_sustain_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("generator.envelope", "grid_row") => {
            render_envelope_grid_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Audio Stream Haptics — the scope widget, or any single calibration row.
        ("module.audio_stream_haptics", "asth_scope") => {
            render_asth_pinned_scope(inner_id, ui, inner_snarl, container_size, bridged_parent, graph_ov_ref);
            return;
        }
        ("module.audio_stream_haptics", "asth_mode_row") => {
            render_asth_pinned_mode(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("module.audio_stream_haptics", eid) if AsthRow::from_element_id(eid).is_some() => {
            render_asth_pinned_row(inner_id, eid, ui, inner_snarl, container_size);
            return;
        }
        // Readout — live value display, scaled to container.
        ("display.readout", "value") => {
            render_readout_value(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Oscilloscope — bare display + bare controls row.
        ("display.oscilloscope", "display") => {
            render_oscilloscope_display(inner_id, ui, inner_snarl, container_size, graph_ov_ref);
            return;
        }
        ("display.oscilloscope", "controls") => {
            render_oscilloscope_controls(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("display.oscilloscope", "grid_row") => {
            render_oscilloscope_grid_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        // Vectorscope — bare display.
        ("display.vectorscope", "display") => {
            render_vectorscope_display(inner_id, ui, inner_snarl, container_size, graph_ov_ref);
            return;
        }
        // Trigger scope — bare display + bare controls row.
        ("display.trigscope", "display") => {
            render_trigscope_display(inner_id, ui, inner_snarl, container_size, graph_ov_ref);
            return;
        }
        ("display.trigscope", "controls") => {
            render_trigscope_controls(inner_id, ui, inner_snarl, container_size);
            return;
        }
        ("display.trigscope", "grid_row") => {
            render_trigscope_grid_row(inner_id, ui, inner_snarl, container_size);
            return;
        }
        _ => {}
    }

    // ── Legacy / unknown element_id ─────────────────────────────────────────
    // Older patches stored `element_id == "default"` (whole-body pin). The new
    // model is per-element only, so render a placeholder asking the user to
    // re-pin via Layout mode rather than displaying a misleading body crop.
    let _ = container_size;
    let _ = inner_snarl;
    let _ = inner_id;
    let _ = module_id;
    let _ = element_id;
    ui.label(egui::RichText::new("Re-pin via Layout mode").small().weak());
}

/// Whether a `(module_id, element_id)` may be PINNED to the config overlay at
/// all — a superset of [`is_editable_element`]. Interactive controls are
/// editable AND passthrough-live; everything else (scopes, readouts, the 3D
/// viewer, previews, images, whole display bodies…) pins as a static REFERENCE
/// you can glance at while tweaking. The pick source is already limited to
/// registered *exposable* elements, so allowing all of them here just drops the
/// M3 "interactive-only" curation the user asked to lift — nothing un-renderable
/// can reach this gate.
pub(crate) fn is_pinnable_element(_module_id: &str, _element_id: &str) -> bool {
    true
}

// ── Whole-module pinned renderers (Remapper / Map Action) ─────────────────────
//
// Renders the full module body scaled to the user-chosen container width and
// vertically cropped to the container height. Content past the crop is reachable
// by mouse-wheel scrolling. On any change to the capture draft or mappings list
// the view auto-snaps back to the top so newly-detected input is always visible.
//
// Strategy: paint the body unscaled into a fresh layer at body-coords, then
// install a TSTransform on that layer (scale + translate) to project body-space
// onto container-space. Using a real layer transform (not `with_visual_transform`)
// is essential so pointer hits inside the body — Learn/Add/× buttons — map back
// correctly through the inverse transform.
//
// The inner module body reads its first input pin to detect a wired AutoMap
// source; we construct that InPin from the *inner* snarl so the body sees the
// same wiring it would when rendered inside the sub-patch editor.

pub(crate) const REMAP_DESIGN_W: f32 = 380.0;

pub(crate) fn remap_body_inputs_for(
    inner_id: NodeId,
    inner_snarl: &Snarl<NodeData>,
) -> Vec<InPin> {
    let n_in = inner_snarl.get_node(inner_id).map(|n| n.inputs.len()).unwrap_or(0);
    (0..n_in)
        .map(|i| inner_snarl.in_pin(InPinId { node: inner_id, input: i }))
        .collect()
}

/// Per-pinned-widget runtime state stashed in egui ctx data.
///   (scroll_offset, last_draft_hash, last_mappings_hash, last_body_height)
///
/// Hashes (not lengths) so swapping one captured button for another — same
/// count, different content — still triggers the auto-scroll-to-top.
///
/// `last_body_height` is the measured body height (body-space px) from the
/// previous frame. It exists so the scroll offset can be clamped BEFORE the
/// clip rect and the layer transform are derived from it — see the "one scroll
/// value per frame" note in `render_remap_whole_module_impl`.
pub(crate) type RemapPinState = (f32, u64, u64, f32);

pub(crate) fn remap_hash_draft(node: &NodeData, with_output: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for s in remapper_read_str_array(node, "draft_input") {
        s.hash(&mut h);
        0u8.hash(&mut h); // separator
    }
    if with_output {
        1u8.hash(&mut h);
        for s in remapper_read_str_array(node, "draft_output") {
            s.hash(&mut h);
            0u8.hash(&mut h);
        }
    }
    h.finish()
}

pub(crate) fn remap_hash_mappings(node: &NodeData) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if let Some(arr) = node.params.get("mappings").and_then(|v| v.as_array()) {
        for m in arr {
            // serde_json::Value already implements Hash via its variants for
            // strings/numbers/bools/null but not for arrays/objects directly.
            // Stringify for a stable fingerprint — patches are small enough
            // that the cost is negligible per frame.
            m.to_string().hash(&mut h);
            0u8.hash(&mut h);
        }
    }
    h.finish()
}

/// Discriminator that makes a whole-module pin's private layer + state keys
/// unique per HOST, not merely per (parent layer, node).
///
/// `ui.layer_id()` alone is NOT enough. Every host renders its pins inside a
/// `CentralPanel`, and egui hardcodes that panel to `LayerId::background()` —
/// so the main canvas, the sub-patch window, and all three overlay viewports
/// (info / menu / config) hand us the *same* `LayerId`. That collided because
/// `Context::to_global` — the layer→transform map behind `set_transform_layer`
/// — is one flat map shared by every viewport, unlike `Memory::areas` which is
/// per-viewport. Two hosts showing the same node wrote a single key and the
/// last writer of the frame won, so one host's shapes got painted through the
/// other host's transform: cards vanishing, or cropping at a boundary with no
/// relation to the pin's own border.
///
/// `ui.id()` additionally separates two pins of the SAME node within one host
/// (the overlay salts each pin with `push_id(("fxi_ov_pin", idx))`, which moves
/// `ui.id()` but never `ui.layer_id()`).
pub(crate) fn pin_host_scope(ui: &egui::Ui) -> egui::Id {
    egui::Id::new((ui.ctx().viewport_id(), ui.layer_id(), ui.id()))
}

/// The host's clip (`clip`, in the host layer's coords) in the coords of a body drawn under
/// `xform` with `Ui::with_visual_transform`, which maps clip rects along with the shapes.
fn body_clip_of_host(clip: egui::Rect, xform: egui::emath::TSTransform) -> egui::Rect {
    let inv = xform.inverse();
    egui::Rect::from_min_max(inv * clip.min, inv * clip.max)
}

pub(crate) fn remap_pin_state_id(ui: &egui::Ui, inner_id: NodeId, tag: &'static str) -> egui::Id {
    egui::Id::new(("fxi_remap_pin_state", pin_host_scope(ui), inner_id.0, tag))
}

pub(crate) fn remap_layer_id(ui: &egui::Ui, inner_id: NodeId, tag: &'static str) -> egui::LayerId {
    // Child layer order MUST match parent_ui.layer_id().order — egui's
    // set_sublayer debug_asserts on mismatched orders (panic message:
    // "Trying to set sublayers across layers of different order").
    // The CentralPanel that hosts the snarl canvas lives in
    // Order::Background, so hardcoding Middle here used to fire the
    // assert in debug builds whenever a sub-patch body rendered.
    egui::LayerId::new(
        ui.layer_id().order,
        egui::Id::new(("fxi_remap_pin_layer", pin_host_scope(ui), inner_id.0, tag)),
    )
}

pub(crate) fn render_remapper_whole_module(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container_size: egui::Vec2,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    panic_shortcut: &crate::app::PanicShortcut,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    is_layout_mode: bool,
) {
    render_remap_whole_module_impl(
        "remapper", REMAP_DESIGN_W, inner_id, ui, inner_snarl, container_size,
        live_signals, panic_shortcut, automap_parent, is_layout_mode,
        "Remapper",
        |id, ins, ui, sn, sigs, panic, am| {
            show_remapper_body(id, ins, ui, sn, sigs, panic, am);
        },
        remap_hash_mappings,
        |n| remap_hash_draft(n, true),
    );
}

pub(crate) fn render_map_action_whole_module(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container_size: egui::Vec2,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    panic_shortcut: &crate::app::PanicShortcut,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    is_layout_mode: bool,
) {
    render_remap_whole_module_impl(
        "map_action", REMAP_DESIGN_W, inner_id, ui, inner_snarl, container_size,
        live_signals, panic_shortcut, automap_parent, is_layout_mode,
        "Map Action",
        |id, ins, ui, sn, sigs, panic, am| {
            show_map_action_body(id, ins, ui, sn, sigs, panic, am);
        },
        remap_hash_mappings,
        |n| remap_hash_draft(n, false),
    );
}

/// Hash of a Touch Zones node's committed zone mappings — re-bases the pinned
/// card list's scroll when a card is added/removed.
pub(crate) fn tz_cards_hash_map(n: &NodeData) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if let Some(v) = n.params.get("zone_maps") { v.to_string().hash(&mut h); }
    n.params.get("sel_zone").map(|v| v.to_string()).unwrap_or_default().hash(&mut h);
    h.finish()
}
/// Hash of the in-flight Learn capture (phase / trigger / picked output) — snaps
/// the scroll to top when a fresh capture begins, mirroring the Remapper draft.
pub(crate) fn tz_cards_hash_draft(n: &NodeData) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for k in ["_tz_phase", "_tz_trig", "_tz_draft_out"] {
        n.params.get(k).map(|v| v.to_string()).unwrap_or_default().hash(&mut h);
    }
    h.finish()
}

/// Pinned Touch Zones mapping-card list — same whole-module treatment (scale +
/// scroll + clip + interaction) the Remapper/Map Action pins use.
pub(crate) fn render_touch_zone_cards_whole_module(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container_size: egui::Vec2,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    panic_shortcut: &crate::app::PanicShortcut,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    is_layout_mode: bool,
) {
    render_remap_whole_module_impl(
        "tz_cards", REMAP_DESIGN_W, inner_id, ui, inner_snarl, container_size,
        live_signals, panic_shortcut, automap_parent, is_layout_mode,
        "Touch Zones",
        |id, _ins, ui, sn, sigs, _panic, am| {
            let visuals = ui.visuals().clone();
            let accent = visuals.selection.bg_fill;
            ui.vertical(|ui| {
                render_touch_zone_cards(id, ui, sn, &visuals, accent, sigs, am);
            });
        },
        tz_cards_hash_map,
        tz_cards_hash_draft,
    );
}

/// Hash of the Combiner's resolution settings (input count + per-pin policy /
/// port overrides + per-port defaults) so the whole-module layout widget
/// re-bases its scroll when the config changes, mirroring the Remapper's
/// capture-hash behaviour.
pub(crate) fn combiner_hash_config(n: &NodeData) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    n.inputs.len().hash(&mut h);
    for key in ["combiner_pin_policy", "combiner_pin_port", "combiner_port_default"] {
        if let Some(v) = n.params.get(key) {
            v.to_string().hash(&mut h);
        }
    }
    h.finish()
}

pub(crate) fn render_combiner_whole_module(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container_size: egui::Vec2,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    panic_shortcut: &crate::app::PanicShortcut,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    is_layout_mode: bool,
) {
    render_remap_whole_module_impl(
        "combiner", REMAP_DESIGN_W, inner_id, ui, inner_snarl, container_size,
        live_signals, panic_shortcut, automap_parent, is_layout_mode,
        "Combiner",
        |id, ins, ui, sn, sigs, _panic, am| {
            show_automap_combiner_body(id, ins, ui, sn, sigs, am, true);
        },
        combiner_hash_config,
        combiner_hash_config,
    );
}

/// Design width for the Network Send/Receive whole-module pin — matches the
/// node body's `set_min_width(170)` with a little breathing room.
pub(crate) const NET_DESIGN_W: f32 = 184.0;

/// Hash of a Network node's config so the whole-module pin re-bases its scroll
/// when the transport / mode changes (mirrors the Combiner's config hash).
pub(crate) fn net_hash_config(n: &NodeData) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for key in ["net_transport", "net_host", "net_port", "net_peer", "net_keep"] {
        if let Some(v) = n.params.get(key) {
            v.to_string().hash(&mut h);
        }
    }
    h.finish()
}

pub(crate) fn render_net_whole_module(
    is_send: bool,
    inner_id: NodeId,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container_size: egui::Vec2,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    panic_shortcut: &crate::app::PanicShortcut,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    is_layout_mode: bool,
) {
    let tag = if is_send { "net_send" } else { "net_recv" };
    render_remap_whole_module_impl(
        tag, NET_DESIGN_W, inner_id, ui, inner_snarl, container_size,
        live_signals, panic_shortcut, automap_parent, is_layout_mode,
        if is_send { "Network Send" } else { "Network Receive" },
        move |id, _ins, ui, sn, _sigs, _panic, am| {
            if is_send {
                show_net_send_body(id, ui, sn, am);
            } else {
                show_net_recv_body(id, ui, sn, am);
            }
        },
        net_hash_config,
        net_hash_config,
    );
}

#[allow(clippy::too_many_arguments)]
/// A finger that came down on a pinned list that can scroll scrolls the list, at the
/// finger's speed whatever the zoom, and nothing else: it stays the list's at either end.
/// Returns the new offset.
fn pinned_touch_scroll(
    ui: &egui::Ui,
    scroller: egui::Id,
    container_rect: egui::Rect,
    parent_to_global: egui::emath::TSTransform,
    offset: f32,
    scale: f32,
    max_offset: f32,
) -> f32 {
    let dy = crate::touch::finger_scroll(
        ui.ctx(), scroller, parent_to_global * container_rect, ui.layer_id(),
        crate::touch::ScrollRank::Widget, max_offset > 0.0,
    );
    if dy == 0.0 {
        return offset;
    }
    (offset - dy / (scale * parent_to_global.scaling)).clamp(0.0, max_offset)
}

pub(crate) fn render_remap_whole_module_impl<BodyFn, MapLenFn, DraftLenFn>(
    tag: &'static str,
    design_w: f32,
    inner_id: NodeId,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container_size: egui::Vec2,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    panic_shortcut: &crate::app::PanicShortcut,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    is_layout_mode: bool,
    placeholder_label: &'static str,
    body_fn: BodyFn,
    map_len_fn: MapLenFn,
    draft_len_fn: DraftLenFn,
)
where
    BodyFn: FnOnce(
        NodeId,
        &[InPin],
        &mut egui::Ui,
        &mut Snarl<NodeData>,
        &std::collections::HashMap<(String, String), Signal>,
        &crate::app::PanicShortcut,
        Option<&AutomapGlowParent<'_>>,
    ),
    MapLenFn:   Fn(&NodeData) -> u64,
    DraftLenFn: Fn(&NodeData) -> u64,
{
    let _ = placeholder_label; // kept on the call sig for future per-module styling

    // ── 1. Reserve the container area in the outer UI ───────────────────────
    // Use no sense — in lock mode the body layer handles interactions; in
    // layout mode the parent UI's drag/resize/right-click handles do.
    let (container_rect, _container_resp) = ui.allocate_exact_size(
        container_size,
        egui::Sense::hover(),
    );

    // Cap min sizes so the scale math stays sane.
    let container_w = container_size.x.max(40.0);
    let container_h = container_size.y.max(20.0);
    let scale = (container_w / design_w).clamp(0.25, 4.0);

    // ── 2. Detect "new capture" — compare current state vs last frame ───────
    // (Skip update in layout mode so the user's chosen scroll position is
    // preserved across layout/lock toggles.)
    //
    // The scroll only re-snaps to the top when *new input is detected* — i.e.
    // the capture draft changes (a freshly pressed gamepad/keyboard chord, or
    // the draft being cleared by Add). It deliberately does NOT re-snap when
    // the user edits an existing mapping (toggling press mode, dragging the
    // time-gap value, flipping hold/turbo) — those mutate the `mappings` array
    // but must leave the user's scroll position where it is. `cur_map_h` is
    // still tracked/persisted for potential future use, but does not gate the
    // re-snap. (For the Combiner, `draft_len_fn == map_len_fn`, so its
    // config-change rebase still fires through the draft path.)
    let state_key = remap_pin_state_id(ui, inner_id, tag);
    let (cur_draft_h, cur_map_h): (u64, u64) = inner_snarl.get_node(inner_id).map(|n| {
        (draft_len_fn(n), map_len_fn(n))
    }).unwrap_or((0, 0));
    let prev: Option<RemapPinState> = ui.ctx().data(|d| d.get_temp(state_key));
    let (prev_offset, prev_draft, _prev_map, prev_body_h) =
        prev.unwrap_or((0.0, cur_draft_h, cur_map_h, 0.0));
    let any_capture_change = (cur_draft_h != prev_draft) && !is_layout_mode;

    // ── 3. Compute pointer-over check via raw input (the body layer above
    //       intercepts the parent's hover Response, so we go to the source).
    //       Convert global pointer → parent-UI local via inverse layer xform.
    let parent_to_global = ui.ctx().layer_transform_to_global(ui.layer_id())
        .unwrap_or(egui::emath::TSTransform::IDENTITY);
    let from_global = parent_to_global.inverse();
    let pointer_over = ui.ctx().input(|i| i.pointer.hover_pos())
        .map(|g| container_rect.contains(from_global * g))
        .unwrap_or(false);

    // ── 4. Compute scroll offset (in body-space px, before scaling) ─────────
    let mut scroll_offset_body = if any_capture_change { 0.0 } else { prev_offset };
    if pointer_over && !is_layout_mode {
        if prev_body_h > container_h / scale {
            crate::canvas::wheel::keep_wheel_from_page(ui.ctx());
        }
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        if wheel != 0.0 {
            scroll_offset_body -= wheel / scale;
        }
    }
    if !is_layout_mode {
        scroll_offset_body = pinned_touch_scroll(
            ui, state_key, container_rect, parent_to_global, scroll_offset_body, scale,
            (prev_body_h - container_h / scale).max(0.0),
        );
    }
    // Gamepad-nav scroll: the nav driver publishes a body-space scroll delta
    // (px) keyed by viewport and inner node id while the user is inside this
    // widget (RemapScroll level). Apply it directly — no pointer-over gate,
    // since the driver only targets the selected widget. Without the viewport
    // in the key, the copy in the main window pushed this one (on the config
    // overlay) all the way down, every frame.
    if !is_layout_mode {
        let scroll_id = egui::Id::new(("gp_nav_remap_scroll", ui.ctx().viewport_id(), inner_id.0));
        let cur_pass = ui.ctx().cumulative_pass_nr();
        if let Some((pass, delta)) = ui.ctx().data(|d| d.get_temp::<(u64, f32)>(scroll_id)) {
            // Accept this frame's or last frame's stamp (driver runs before the
            // body paints, but allow a 1-frame lag for safety).
            if cur_pass.saturating_sub(pass) <= 1 {
                scroll_offset_body += delta;
            }
        }
    }

    // ── 4b. Auto-scroll while a card is being drag-reordered ────────────────
    // The body (rendered below) sets a per-body-layer flag while a mapping card
    // is being dragged. When the drag pointer nears the top/bottom edge of the
    // visible band, nudge the scroll so off-screen rows come into reach. We
    // read last frame's flag (the body renders after this point); the drag
    // spans many frames so the one-frame lag is invisible. A repaint is
    // requested so the scroll keeps advancing even with a stationary pointer.
    if !is_layout_mode {
        let drag_flag_id = egui::Id::new((
            "fxi_reorder_drag_active",
            remap_layer_id(ui, inner_id, tag),
        ));
        let drag_active = ui.ctx().data(|d| d.get_temp::<bool>(drag_flag_id)).unwrap_or(false);
        if drag_active {
            if let Some(g) = ui.ctx().input(|i| i.pointer.hover_pos()) {
                let local = from_global * g; // parent-UI/container coords
                // Edge band: within this many px of the container's top/bottom
                // triggers auto-scroll, ramping to `max_speed` at the very edge.
                let band = 28.0_f32.min(container_h * 0.4);
                let max_speed = 14.0_f32; // body px per frame at the edge
                let mut delta = 0.0;
                let dist_top = local.y - container_rect.top();
                let dist_bot = container_rect.bottom() - local.y;
                if dist_top < band {
                    let t = ((band - dist_top) / band).clamp(0.0, 1.0);
                    delta -= max_speed * t / scale;
                } else if dist_bot < band {
                    let t = ((band - dist_bot) / band).clamp(0.0, 1.0);
                    delta += max_speed * t / scale;
                }
                if delta != 0.0 {
                    scroll_offset_body += delta;
                    request_repaint_throttled(ui.ctx());
                    // Publish the applied scroll delta so the dragged card can
                    // add it to its visual lift and stay glued to the pointer
                    // while the body scrolls under it. (`begin` consumes it.)
                    let comp_id = egui::Id::new((
                        "fxi_reorder_scroll_comp",
                        remap_layer_id(ui, inner_id, tag),
                    ));
                    ui.ctx().data_mut(|d| d.insert_temp(comp_id, delta));
                }
            }
        }
    }

    // ── 4c. Freeze ONE scroll value for the whole frame ─────────────────────
    // Everything downstream — the clip band, the layer transform, and the
    // scrollbar geometry — must be derived from the SAME offset, or the body
    // gets painted at one position and clipped at another (content cropping at
    // a boundary unrelated to the pin's border, or vanishing entirely).
    //
    // That forces the clamp to happen HERE, before the body renders. This
    // frame's body height isn't known yet, so we clamp against the previous
    // frame's measurement; a body that just grew becomes scrollable to its new
    // bottom one frame later, which is invisible. (Frame 1 has no measurement,
    // but also starts at offset 0, so clamping to 0 is already correct.)
    if prev_body_h > 0.0 {
        let max_prev = (prev_body_h - container_h / scale).max(0.0);
        scroll_offset_body = scroll_offset_body.clamp(0.0, max_prev);
    } else {
        scroll_offset_body = scroll_offset_body.max(0.0);
    }
    let render_scroll = scroll_offset_body;

    // ── 5. Render the body — two paths depending on mode ────────────────────
    //
    // LOCK mode (live, interactive):
    //   Paint into a fresh transform layer; install a TSTransform that
    //   scales + scrolls + composes with the parent layer's transform.
    //   This is the only way to get true scaled visuals with working
    //   input routing.
    //
    // LAYOUT mode (preview, non-interactive):
    //   Use `ui.with_visual_transform` to scale visuals only — no layer,
    //   no input claim. Parent UI's drag / resize / right-click handles
    //   stay fully responsive because there is no competing layer above.
    let inputs = remap_body_inputs_for(inner_id, inner_snarl);
    let body_h: f32;

    if is_layout_mode {
        // Visual-only transform: scale around (0,0), then translate so
        // body-origin lands at `container_rect.min`. with_visual_transform
        // re-bases existing shape coords; we still pre-allocate a child
        // UI at body-coord origin (0,0) so widgets compute their rects in
        // a normalized space before the visual transform reapplies them.
        let xform = egui::emath::TSTransform::new(
            container_rect.min.to_vec2()
                - egui::vec2(0.0, scroll_offset_body * scale),
            scale,
        );
        // What the host shows of the pin, in body coords: the band is cut to it too, or a
        // pin partly scrolled out of an Easy layout drew over the header above it.
        let host_clip = body_clip_of_host(ui.clip_rect(), xform);
        let inner = ui.with_visual_transform(xform, |ui| {
            let body_max_rect = egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(design_w, 100_000.0),
            );
            let mut body_ui = ui.new_child(
                egui::UiBuilder::new().max_rect(body_max_rect),
            );
            // Clip to the visible band in body coords; with_visual_transform
            // will re-base these shapes into the container_rect on paint.
            let visible_band = egui::Rect::from_min_size(
                egui::pos2(0.0, scroll_offset_body),
                egui::vec2(design_w, container_h / scale),
            );
            body_ui.set_clip_rect(visible_band.intersect(host_clip));
            body_ui.add_enabled_ui(false, |body_ui| {
                body_fn(
                    inner_id,
                    &inputs,
                    body_ui,
                    inner_snarl,
                    live_signals,
                    panic_shortcut,
                    automap_parent,
                );
            });
            body_ui.min_rect().height().max(1.0)
        });
        body_h = inner.inner;
    } else {
        let body_layer = remap_layer_id(ui, inner_id, tag);
        // The card list on a layer of its own, scrolled under a top part that stays put -
        // the status, the drafts and the Learn / Choose / Add row - when the body asked for
        // one last frame (`mapping_list_ui`). A body that doesn't scrolls whole, as before.
        let split_id = state_key.with("split_list");
        let split = ui.ctx().data(|d| d.get_temp::<bool>(split_id)).unwrap_or(false);
        let list_layer = egui::LayerId::new(
            ui.layer_id().order,
            egui::Id::new(("fxi_remap_list_layer", pin_host_scope(ui), inner_id.0, tag)),
        );
        let top_scroll = if split { 0.0 } else { render_scroll };
        let body_max_rect = egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(REMAP_DESIGN_W, 100_000.0),
        );
        let mut body_ui = ui.new_child(
            egui::UiBuilder::new()
                .layer_id(body_layer)
                .max_rect(body_max_rect),
        );
        let visible_band = egui::Rect::from_min_size(
            egui::pos2(0.0, top_scroll),
            egui::vec2(REMAP_DESIGN_W, container_h / scale),
        );
        // Intersect with the parent UI's clip rect mapped into body-local
        // coords. Without this, the body_layer paints into Order::Middle
        // and can escape the canvas viewport (spilling onto tab bars, side
        // panels, etc.) when the host node sits near the canvas edge.
        //
        // `ui.clip_rect()` is in PARENT-layer coords (not screen), so we
        // map it through only `local_xform.inverse()` — NOT through
        // `parent_to_global` — to reach body-local coords. Doing both
        // would over-transform and collapse the clip to an empty rect.
        //
        // `local_xform` is built once here from `render_scroll` and is the
        // exact transform installed on the layer — deriving the clip from
        // anything else is what let content and clip drift apart.
        let parent_clip_local = ui.clip_rect();
        let local_translation = container_rect.min.to_vec2()
            - egui::vec2(0.0, top_scroll * scale);
        let local_xform = egui::emath::TSTransform::new(local_translation, scale);
        let inv_local = local_xform.inverse();
        // Installed BEFORE the body renders, so the global rects its cards publish
        // for gamepad nav (glow, auto-scroll) are where they paint THIS frame. Put
        // in afterwards, the body read last frame's transform: while the Easy body
        // scrolled, every highlight trailed its card by a frame.
        ui.ctx().set_transform_layer(body_layer, parent_to_global * local_xform);
        ui.ctx().set_sublayer(ui.layer_id(), body_layer);
        // The list's own visible band, for a focused card to scroll into
        // (`nav_scroll_into_view`). Not the clip: that is also cut by whatever
        // hosts the pin, and the host scrolls itself (the Easy body does).
        let band_pass = ui.ctx().cumulative_pass_nr();
        ui.ctx().data_mut(|d| d.insert_temp(nav_band_id(body_layer), (band_pass, visible_band)));
        let parent_clip_body = egui::Rect::from_min_max(
            inv_local * parent_clip_local.min,
            inv_local * parent_clip_local.max,
        );
        let final_clip = visible_band.intersect(parent_clip_body);
        body_ui.set_clip_rect(final_clip);
        // Offered every frame - a body takes it or doesn't - while `split` (whether it
        // was taken last frame) says whether the top part stays put.
        {
            let hook = ListHook {
                pass: band_pass,
                layer: list_layer,
                parent_layer: ui.layer_id(),
                container_min: container_rect.min,
                scale,
                scroll: render_scroll,
                parent_to_global,
                parent_clip: parent_clip_local,
                band_h: container_h / scale,
                design_w,
            };
            ui.ctx().data_mut(|d| d.insert_temp(list_hook_id(inner_id), hook));
        }

        body_fn(
            inner_id,
            &inputs,
            &mut body_ui,
            inner_snarl,
            live_signals,
            panic_shortcut,
            automap_parent,
        );
        // A hook the body didn't take is not left for a body drawn later.
        ui.ctx().data_mut(|d| d.remove::<ListHook>(list_hook_id(inner_id)));
        // Where the scrolled list went, if the body asked for one: from where the top part
        // ended to the list's last card, in body coordinates.
        let extent: Option<(f32, f32)> = ui
            .ctx()
            .data_mut(|d| d.remove_temp::<(u64, f32, f32)>(list_extent_id(inner_id)))
            .filter(|(pass, _, _)| *pass == band_pass)
            .map(|(_, top, bottom)| (top, bottom));
        ui.ctx().data_mut(|d| d.insert_temp(split_id, extent.is_some()));
        let list_top = extent.filter(|_| split).map_or(0.0, |(top, _)| top);
        // Where the part that stays put ends, for a body's card window to keep a card in
        // view under it at its smallest (`card_window`).
        ui.ctx().data_mut(|d| d.insert_temp(state_key.with("list_top"), list_top));
        // Drawn as a pin, the layout keeps the pin at least that tall too - the part that
        // stays put and one card under it - at whatever scale its width gives it
        // (`layout_edit::clamp_pin_frame_to_content`).
        if list_top > 0.0 {
            if let Some(ws_key) = ui.ctx().data(|d| d.get_temp::<egui::Id>(pin_ws_key_scratch())) {
                ui.ctx().data_mut(|d| d.insert_temp(pin_min_body_h_id(ws_key), list_top + ONE_CARD_H));
            }
        }
        body_h = match extent.filter(|_| split) {
            // The list scrolls under the top part: it can go as far as its bottom.
            Some((_, bottom)) => bottom.max(1.0),
            None => body_ui.min_rect().height().max(1.0),
        };

        // Now that the real body height is known, work out where the offset
        // SHOULD settle. This never feeds back into this frame's clip or
        // transform (see 4c) — it is the value handed to the next frame.
        let max_offset_body = (body_h - container_h / scale).max(0.0);

        // ── Scrollbar — painted INTO the body layer so it shares the layer's
        //    z-order (always above the body widgets, never lost behind a
        //    sublayer). Coordinates are in body-space; we add `scroll_offset_body`
        //    to the Y so the scrollbar stays stationary on screen as the body
        //    scrolls (the body layer's translation includes -scroll_offset_body*scale).
        let mut new_scroll = render_scroll.clamp(0.0, max_offset_body);
        if max_offset_body > 0.5 {
            // Visible band in body coords — must match the clip band above,
            // so it uses `render_scroll`, not the settled `new_scroll`.
            // Split, the track runs down the list's own band, under the top part.
            let band_top = render_scroll + list_top;
            let band_h_body = container_h / scale - list_top;
            // Scrollbar geometry, all in body-coords. Convert pixel sizes to
            // body-coords by dividing by `scale` so the on-screen size stays
            // constant regardless of the user's zoom on the widget.
            let sb_w_body = 6.0 / scale;
            let sb_inset_body = 1.0 / scale;
            let track_x_min = design_w - sb_w_body - sb_inset_body;
            let track_y_min = band_top + sb_inset_body;
            let track_y_max = band_top + band_h_body - sb_inset_body;
            let track_h = (track_y_max - track_y_min).max(1.0);
            let track_rect = egui::Rect::from_min_max(
                egui::pos2(track_x_min, track_y_min),
                egui::pos2(track_x_min + sb_w_body, track_y_max),
            );

            let visible_frac = (band_h_body / (body_h - list_top).max(1.0)).clamp(0.05, 1.0);
            let min_thumb_body = 14.0 / scale;
            let thumb_h = (track_h * visible_frac).max(min_thumb_body);
            let scroll_frac = (render_scroll / max_offset_body).clamp(0.0, 1.0);
            let thumb_y = track_y_min + (track_h - thumb_h) * scroll_frac;
            let thumb_rect = egui::Rect::from_min_size(
                egui::pos2(track_x_min, thumb_y),
                egui::vec2(sb_w_body, thumb_h),
            );

            // Interaction on the body layer at thumb_rect (body-coords).
            // A drag result lands in `new_scroll` and therefore takes effect on
            // the NEXT frame — same-frame application would move the body out
            // from under the clip band this frame's shapes were tessellated to.
            let drag_id = egui::Id::new(("fxi_remap_sb_drag", body_layer, inner_id.0));
            let mut list_bar_ui = (split && extent.is_some()).then(|| {
                let mut u = ui.new_child(
                    egui::UiBuilder::new()
                        .layer_id(list_layer)
                        .max_rect(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(design_w, 100_000.0))),
                );
                // The list band, cut by whatever hosts the pin (the Easy body scrolls
                // it away), mapped through the list layer's own transform.
                let inv_list = egui::emath::TSTransform::new(
                    container_rect.min.to_vec2() - egui::vec2(0.0, render_scroll * scale),
                    scale,
                )
                .inverse();
                let host = egui::Rect::from_min_max(inv_list * parent_clip_local.min, inv_list * parent_clip_local.max);
                u.set_clip_rect(
                    egui::Rect::from_min_max(egui::pos2(0.0, band_top), egui::pos2(design_w, band_top + band_h_body))
                        .intersect(host),
                );
                u
            });
            let body_ui: &mut egui::Ui = match list_bar_ui.as_mut() {
                Some(u) => u,
                None => &mut body_ui,
            };
            let thumb_resp = body_ui.interact(thumb_rect, drag_id, egui::Sense::click_and_drag());
            if thumb_resp.drag_started() {
                body_ui.ctx().data_mut(|d| d.insert_temp(drag_id, (render_scroll, 0.0f32)));
            }
            if thumb_resp.dragged() {
                let track_travel = (track_h - thumb_h).max(1.0);
                // drag_delta is in body layer coords (already scale-adjusted by
                // the layer's inverse transform). track_travel in same coords.
                let body_per_track_px = max_offset_body / track_travel;
                let (start, acc) = body_ui.ctx().data(|d| d.get_temp::<(f32, f32)>(drag_id))
                    .unwrap_or((render_scroll, 0.0));
                let new_acc = acc + thumb_resp.drag_delta().y;
                body_ui.ctx().data_mut(|d| d.insert_temp(drag_id, (start, new_acc)));
                new_scroll = (start + new_acc * body_per_track_px)
                    .clamp(0.0, max_offset_body);
            }
            if thumb_resp.drag_stopped() {
                body_ui.ctx().data_mut(|d| d.remove_temp::<(f32, f32)>(drag_id));
            }

            let painter = body_ui.painter();
            let track_col = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 14);
            painter.rect_filled(track_rect, 2.0 / scale, track_col);
            let thumb_col = if thumb_resp.dragged() {
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 180)
            } else if thumb_resp.hovered() {
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 140)
            } else {
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 90)
            };
            painter.rect_filled(thumb_rect, 2.0 / scale, thumb_col);
        }

        // Settled offset for the next frame (scrollbar drag + real-height clamp).
        scroll_offset_body = new_scroll;
    }

    // ── 6. Re-clamp scroll offset (in layout-mode path it isn't set above) ──
    let max_offset_body = (body_h - container_h / scale).max(0.0);
    if scroll_offset_body < 0.0 { scroll_offset_body = 0.0; }
    if scroll_offset_body > max_offset_body { scroll_offset_body = max_offset_body; }

    // ── 9. Persist updated state for next frame ─────────────────────────────
    ui.ctx().data_mut(|d| {
        d.insert_temp::<RemapPinState>(
            state_key,
            (scroll_offset_body, cur_draft_h, cur_map_h, body_h),
        );
    });
}


/// Where a whole-module card pin says how tall it has to stay, in body points at its design
/// width: its top part and one card (see `render_remap_whole_module_impl`).
pub(crate) fn pin_min_body_h_id(ws_key: egui::Id) -> egui::Id {
    ws_key.with("min_body_h")
}

/// About one mapping card, in body points: what a card window keeps in view under its top
/// part at the smallest (`card_window`).
const ONE_CARD_H: f32 = 76.0;

/// A module body's mapping cards the way a Remapper's are on the canvas: the part above the
/// cards - the zone tabs, the drafts, Learn / Choose / Add - stays put, and the cards scroll
/// in a window under it (`render_remap_whole_module_impl`, which the body's
/// `mapping_list_ui` call splits). The bar under the window sets its height, growing or
/// shrinking the frame by as much, never below the top part and one card; double-clicked,
/// the window is as tall as what it holds again, which it is until the bar is first
/// dragged. They were drawn straight into the body, every card making the module taller -
/// and 3DOF's two Lean lists shared one scroll, the first pushing the second out of view.
/// Returns the window's rect (the pinnable `cards` element's).
#[allow(clippy::too_many_arguments)]
/// While a whole-module widget's body draws, which sections of it the pin leaves out and
/// whether it keeps them open (`ExposedModule::hidden_sections` / `sections_open`), for
/// `curve_rows::section`.
#[derive(Clone, Debug, Default)]
pub(crate) struct WidgetSectionRules {
    pub node: usize,
    pub module: String,
    pub hidden: Vec<String>,
    pub open: bool,
}

fn widget_section_rules_id() -> egui::Id {
    egui::Id::new("fxi_widget_section_rules")
}

fn widget_sections_seen_id(node: usize, module: &str) -> egui::Id {
    egui::Id::new(("fxi_widget_sections_seen", node, module))
}

/// The section rules for node `node`'s body, while it draws in a whole-module widget.
pub(crate) fn widget_section_rules(ctx: &egui::Context, node: NodeId) -> Option<WidgetSectionRules> {
    let rules: Option<WidgetSectionRules> = ctx.data(|d| d.get_temp(widget_section_rules_id()));
    rules.filter(|r| r.node == node.0)
}

/// Note section `key` (headed `title`) of the body a widget is drawing, shown or not.
pub(crate) fn note_widget_section(ctx: &egui::Context, rules: &WidgetSectionRules, key: &str, title: &str) {
    ctx.data_mut(|d| {
        let seen = d.get_temp_mut_or_default::<Vec<(String, String)>>(widget_sections_seen_id(rules.node, &rules.module));
        if !seen.iter().any(|(k, _)| k == key) {
            seen.push((key.to_string(), title.to_string()));
        }
    });
}

/// The sections, `(key, title)`, the body of module `module` (node `node`) had when a widget
/// last drew it whole - hidden ones too - for the Inspector to offer.
pub(crate) fn widget_sections(ctx: &egui::Context, node: usize, module: &str) -> Vec<(String, String)> {
    ctx.data(|d| d.get_temp(widget_sections_seen_id(node, module))).unwrap_or_default()
}

/// While a whole-module widget's body draws for a layout being edited, its node. A part of
/// the body with a layer of its own (`card_window`'s cards) is drawn on the host's layer then,
/// as a pinned mapping body is while its layout is edited: scaled with the shapes, so with the
/// widget's zoom, and taking no input. On a layer of its own it missed the zoom - only the
/// host's shapes are scaled while the layout is edited - so its cards came out full size and
/// out past the widget, and over the host's layer it took the pointer from the layout's handles.
fn widget_layout_id() -> egui::Id {
    egui::Id::new("fxi_module_widget_layout")
}

pub(crate) fn card_window<BodyFn, MapLenFn, DraftLenFn>(
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    node_id: NodeId,
    tag: &'static str,
    width: f32,
    height_key: &str,
    band: f32,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    panic_shortcut: &crate::app::PanicShortcut,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    body_fn: BodyFn,
    map_len_fn: MapLenFn,
    draft_len_fn: DraftLenFn,
    fixed_h: Option<f32>,
) -> egui::Rect
where
    BodyFn: FnOnce(
        NodeId,
        &[InPin],
        &mut egui::Ui,
        &mut Snarl<NodeData>,
        &std::collections::HashMap<(String, String), Signal>,
        &crate::app::PanicShortcut,
        Option<&AutomapGlowParent<'_>>,
    ),
    MapLenFn: Fn(&NodeData) -> u64,
    DraftLenFn: Fn(&NodeData) -> u64,
{
    let scale = (width.max(40.0) / REMAP_DESIGN_W).clamp(0.25, 4.0);
    let state_key = remap_pin_state_id(ui, node_id, tag);
    let natural = ui
        .ctx()
        .data(|d| d.get_temp::<RemapPinState>(state_key))
        .map(|s| s.3)
        .filter(|h| *h > 1.0)
        .map(|h| h * scale);
    let list_top = ui.ctx().data(|d| d.get_temp::<f32>(state_key.with("list_top"))).unwrap_or(0.0);
    let min_h = ((list_top + ONE_CARD_H) * scale).max(40.0);
    let set_h = snarl
        .get_node(node_id)
        .and_then(|n| n.params.get(height_key))
        .and_then(|v| v.as_f64())
        .map(|h| h as f32);
    let h = match (fixed_h, set_h) {
        (Some(h), _) => h.max(min_h),
        (None, Some(h)) => h.max(min_h),
        (None, None) => natural.unwrap_or(200.0),
    };
    let top_left = ui.cursor().min;
    let laid_out = ui.ctx().data(|d| d.get_temp::<usize>(widget_layout_id())) == Some(node_id.0);
    // A card window keeps its own height, by its own bar: the pin it's drawn in (3DOF to 2D
    // pinned whole, its Lean lists) isn't held to "its top part and one card" the way a card
    // module pinned whole is. That floor, read at the pin's width, held the widget's height to
    // its width - widened, it only grew taller.
    let outer_pin = ui.ctx().data_mut(|d| {
        let k = d.get_temp::<egui::Id>(pin_ws_key_scratch());
        d.remove::<egui::Id>(pin_ws_key_scratch());
        k
    });
    render_remap_whole_module_impl(
        tag, REMAP_DESIGN_W, node_id, ui, snarl, egui::vec2(width, h),
        live_signals, panic_shortcut, automap_parent, laid_out, "",
        body_fn, map_len_fn, draft_len_fn,
    );
    if let Some(k) = outer_pin {
        ui.ctx().data_mut(|d| d.insert_temp(pin_ws_key_scratch(), k));
    }
    let rect = egui::Rect::from_min_size(top_left, egui::vec2(width, h));
    // A window given its height (`fixed_h`, a column beside the
    // rest of a body that sets it) has no bar of its own to drag it taller.
    if fixed_h.is_some() {
        return rect;
    }
    let (bar, _) = ui.allocate_exact_size(egui::vec2(width, 8.0), egui::Sense::hover());
    let (dy, reset) = super::kit::resize_bar(ui, bar, (tag, "card_window_bar", node_id), true,
        "Drag to make the card list taller or shorter; the cards scroll in what it has.\n\
         Double-click to let it be as tall as its cards.");
    if dy != 0.0 || reset {
        if let Some(n) = snarl.get_node_mut(node_id) {
            if reset {
                n.params.remove(height_key);
            } else {
                n.params.insert(height_key.to_string(), serde_json::json!((h + dy).max(min_h)));
                super::kit::grow_frame(n, band, dy);
            }
        }
    }
    rect
}

/// Where a pinned mapping body's card list goes this frame: set by
/// `render_remap_whole_module_impl` before it draws the body, taken by the body's
/// [`mapping_list_ui`] call. Everything needed to put the list on its own scrolled layer.
#[derive(Clone, Copy)]
struct ListHook {
    pass: u64,
    layer: egui::LayerId,
    parent_layer: egui::LayerId,
    container_min: egui::Pos2,
    scale: f32,
    scroll: f32,
    parent_to_global: egui::emath::TSTransform,
    /// The host's clip, in its own layer's coordinates.
    parent_clip: egui::Rect,
    /// The pin's height, in body coordinates.
    band_h: f32,
    design_w: f32,
}

fn list_hook_id(node: NodeId) -> egui::Id {
    egui::Id::new(("fxi_remap_list_hook", node.0))
}

fn list_extent_id(node: NodeId) -> egui::Id {
    egui::Id::new(("fxi_remap_list_extent", node.0))
}

/// A mapping body's card list, on the layer the pin scrolls (see [`mapping_list_ui`]).
/// Derefs to its `Ui`; dropped, it tells the renderer how far down the list went.
pub(crate) struct ScrolledList {
    ui: egui::Ui,
    node: NodeId,
    top: f32,
    pass: u64,
}

impl std::ops::Deref for ScrolledList {
    type Target = egui::Ui;
    fn deref(&self) -> &egui::Ui {
        &self.ui
    }
}

impl std::ops::DerefMut for ScrolledList {
    fn deref_mut(&mut self) -> &mut egui::Ui {
        &mut self.ui
    }
}

impl Drop for ScrolledList {
    fn drop(&mut self) {
        let bottom = self.ui.min_rect().bottom().max(self.top);
        let (key, pass, top) = (list_extent_id(self.node), self.pass, self.top);
        self.ui.ctx().data_mut(|d| d.insert_temp(key, (pass, top, bottom)));
    }
}

/// The `Ui` a mapping body draws its card list in. Pinned, that is a layer of its own that
/// scrolls under the part of the body drawn before this call - the status, the drafts and
/// the Learn / Choose / Add row stay at the top of the pin, in view, while the cards scroll.
/// Anywhere else (a module on the canvas, a body not pinned whole) there is nothing to
/// split and this is `None`: the body goes on drawing in the `ui` it has.
///
/// Call it where the list starts, whether or not there are cards yet, so the split holds.
pub(crate) fn mapping_list_ui(ui: &mut egui::Ui, node: NodeId) -> Option<ScrolledList> {
    let hook: ListHook = ui.ctx().data(|d| d.get_temp(list_hook_id(node)))?;
    ui.ctx().data_mut(|d| d.remove::<ListHook>(list_hook_id(node)));
    let pass = ui.ctx().cumulative_pass_nr();
    if hook.pass != pass {
        return None;
    }
    let top = ui.cursor().min.y;
    let left = ui.cursor().min.x;
    let width = ui.available_width();
    // The list's own transform: scaled as the body is, and scrolled.
    let local = egui::emath::TSTransform::new(
        hook.container_min.to_vec2() - egui::vec2(0.0, hook.scroll * hook.scale),
        hook.scale,
    );
    ui.ctx().set_transform_layer(hook.layer, hook.parent_to_global * local);
    ui.ctx().set_sublayer(hook.parent_layer, hook.layer);
    // What of it is in view: under the top part, down to the bottom of the pin.
    let band = egui::Rect::from_min_max(
        egui::pos2(0.0, top + hook.scroll),
        egui::pos2(hook.design_w, hook.band_h + hook.scroll),
    );
    let inv = local.inverse();
    let host = egui::Rect::from_min_max(inv * hook.parent_clip.min, inv * hook.parent_clip.max);
    ui.ctx().data_mut(|d| d.insert_temp(nav_band_id(hook.layer), (pass, band)));
    let mut list = ui.new_child(
        egui::UiBuilder::new()
            .layer_id(hook.layer)
            .max_rect(egui::Rect::from_min_size(egui::pos2(left, top), egui::vec2(width, 100_000.0)))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    list.set_clip_rect(band.intersect(host));
    Some(ScrolledList { ui: list, node, top, pass })
}

// ── Per-element pinned renderers ──────────────────────────────────────────────
//
// These render a single UI element of a module sized to the user's chosen
// container, with no extra controls / labels around it. They intentionally
// avoid exposing buttons that would mutate the inner module's I/O structure
// (e.g. add/remove pins, Learn, Clear unused).

pub(crate) fn render_knob_value(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container: egui::Vec2,
) {
    let (value, bipolar) = inner_snarl.get_node(inner_id).map(|n| {
        let v = n.params.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let b = n.params.get("bipolar").and_then(|v| v.as_bool()).unwrap_or(false);
        (v, b)
    }).unwrap_or((0.0, false));

    let (lo, hi) = if bipolar { (-1.0f32, 1.0f32) } else { (0.0f32, 1.0f32) };
    let mut v = value.clamp(lo, hi);

    let avail = egui::vec2(container.x.max(40.0), container.y.max(20.0));
    let aspect = avail.x / avail.y.max(1.0);
    let (rect, resp) = ui.allocate_exact_size(avail, egui::Sense::click_and_drag());

    let mut value_changed = false;
    if resp.double_clicked() {
        v = 0.0f32.clamp(lo, hi);
        value_changed = true;
    } else if resp.dragged() {
        let delta = resp.drag_delta();
        let range = hi - lo;
        let norm_delta = if aspect >= 2.0 { delta.x / rect.width() } else { -delta.y / rect.height() };
        v = (v + norm_delta * range).clamp(lo, hi);
        value_changed = true;
    }
    if resp.hovered() {
        let scroll = crate::canvas::wheel::value_wheel(ui);
        if scroll != 0.0 {
            v = (v + scroll * 0.005 * (hi - lo)).clamp(lo, hi);
            value_changed = true;
        }
    }

    let t = (v - lo) / (hi - lo);
    let painter = ui.painter_at(rect);
    let active = resp.hovered() || resp.dragged();
    if aspect >= 2.0 {
        draw_knob_h_fader(&painter, rect, t, bipolar, active);
    } else if aspect <= 0.5 {
        draw_knob_v_fader(&painter, rect, t, bipolar, active);
    } else {
        draw_knob_rotary(&painter, rect, t, bipolar, active);
    }

    if value_changed {
        if let Some(node) = inner_snarl.get_node_mut(inner_id) {
            if let Some(n) = Number::from_f64(v as f64) {
                node.params.insert("value".to_string(), Value::Number(n));
            }
        }
    }
}

pub(crate) fn render_constant_value(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container: egui::Vec2,
) {
    let value = inner_snarl.get_node(inner_id)
        .and_then(|n| n.params.get("value").and_then(|v| v.as_f64()))
        .unwrap_or(0.0) as f32;
    let mut v = value;
    // Use the full container for the dragvalue; the box IS the whole pin, so
    // (like the readout) its text scales with the container height rather
    // than staying at theme size inside an ever-larger box.
    ui.set_max_width(container.x);
    let h = container.y.max(18.0);
    let font_scale = (h / 24.0).clamp(0.6, 3.5);
    if (font_scale - 1.0).abs() > 0.02 {
        for (_, font_id) in ui.style_mut().text_styles.iter_mut() {
            font_id.size = (font_id.size * font_scale).max(6.0);
        }
    }
    if ui.add_sized([container.x, h], egui::DragValue::new(&mut v).speed(0.01)).changed() {
        if let Some(node) = inner_snarl.get_node_mut(inner_id) {
            if let Some(n) = Number::from_f64(v as f64) {
                node.params.insert("value".to_string(), Value::Number(n));
            }
        }
    }
}

pub(crate) fn render_switch_toggle(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container: egui::Vec2,
    outer_snapshot: Option<&Snarl<NodeData>>,
    outer_id: NodeId,
) {
    let active = inner_snarl.get_node(inner_id).map(read_switch_active).unwrap_or(false);
    let state = inner_snarl.get_node(inner_id)
        .map(|n| read_switch_state(n, active))
        .unwrap_or(SwitchState {
            caption: (if active { "ON" } else { "OFF" }).to_string(),
            svg_data: String::new(), svg_rev: 0, pos: CaptionPos::Right,
        });

    // Per-pin color override lookup from the outer sub-patch's items list.
    let override_ = outer_snapshot
        .and_then(|outer| outer.get_node(outer_id))
        .and_then(|n| n.subpatch.as_ref())
        .and_then(|sp| sp.items.iter().find_map(|it| match it {
            LayoutItem::Module(m)
                if m.inner_node_id == inner_id.0 && m.element_id == "toggle" =>
                m.switch_override.clone(),
            _ => None,
        }))
        .unwrap_or_default();

    // Resolve effective fill / outline / text colors. Override fields beat
    // theme defaults; defaults match the canvas-side body styling.
    let theme_fill = if active {
        ui.style().visuals.selection.bg_fill
    } else {
        ui.style().visuals.widgets.inactive.bg_fill
    };
    let theme_stroke = super::kit::toggle_outline(&ui.style().visuals, active, false).color;
    let theme_text = if active {
        ui.style().visuals.strong_text_color()
    } else {
        ui.style().visuals.text_color()
    };
    let (ov_fill, ov_outline, ov_text) = if active {
        (override_.fill_on, override_.outline_on, override_.text_on)
    } else {
        (override_.fill_off, override_.outline_off, override_.text_off)
    };
    let fill_col    = ov_fill.map(rgba_to_color32).unwrap_or(theme_fill);
    let outline_col = ov_outline.map(rgba_to_color32).unwrap_or(theme_stroke);
    let text_col    = ov_text.map(rgba_to_color32).unwrap_or(theme_text);
    let outline_px  = override_.outline_px.unwrap_or(1.0);

    let avail = egui::vec2(container.x.max(24.0), container.y.max(16.0));
    let (rect, resp) = ui.allocate_exact_size(avail, egui::Sense::click());

    let painter = ui.painter_at(rect);
    painter.rect(rect, 4.0, fill_col,
        egui::Stroke::new(outline_px, outline_col), egui::StrokeKind::Inside);
    paint_switch_content(ui, rect, inner_id.0, &state, active, text_col);

    if resp.clicked() {
        if let Some(node) = inner_snarl.get_node_mut(inner_id) {
            switch_handle_click(node, active);
        }
    }
}

/// Pinned-Text renderer: scale by width, crop by height with scrollbar,
/// auto-scroll to top when the text content hash changes. Mirrors the
/// Remapper whole-module pin pattern. Per-pin color override is read by
/// finding this `inner_id` in `outer_snapshot`'s `exposed_modules` list.
pub(crate) fn render_label_text_pinned_scroll(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container_size: egui::Vec2,
    outer_snapshot: Option<&Snarl<NodeData>>,
    outer_id: NodeId,
    is_layout_mode: bool,
) {
    use std::hash::{Hash, Hasher};

    // ── 1. Resolve text + module-native styling ─────────────────────────────
    let (text, base_font, base_col) = inner_snarl.get_node(inner_id).map(|n| {
        let t = n.params.get("text").and_then(|v| v.as_str()).unwrap_or("Label").to_string();
        let f = n.params.get("font_size").and_then(|v| v.as_f64()).unwrap_or(14.0) as f32;
        let c = read_label_color(n);
        (t, f, c)
    }).unwrap_or_else(|| ("Label".to_string(), 14.0, egui::Color32::from_rgb(220, 220, 220)));

    // ── 2. Per-pin override lookup ──────────────────────────────────────────
    let override_ = outer_snapshot
        .and_then(|outer| outer.get_node(outer_id))
        .and_then(|n| n.subpatch.as_ref())
        .and_then(|sp| sp.exposed_modules.iter().find(|e|
            e.inner_node_id == inner_id.0 && e.element_id == "text"
        ))
        .and_then(|e| e.text_override.clone())
        .unwrap_or_default();
    let fill_col = override_.fill
        .map(rgba_to_color32)
        .unwrap_or(base_col);
    let outline_col = override_.outline.map(rgba_to_color32).unwrap_or(egui::Color32::TRANSPARENT);
    let outline_px = override_.outline_px.unwrap_or(0.0);

    // ── 3. Container reservation + scale ────────────────────────────────────
    let (container_rect, _) = ui.allocate_exact_size(container_size, egui::Sense::hover());
    let design_w: f32 = 200.0;
    let container_w = container_size.x.max(40.0);
    let container_h = container_size.y.max(16.0);
    let scale = (container_w / design_w).clamp(0.25, 4.0);

    // ── 4. State key (per HOST + inner node) — see `pin_host_scope` ─────────
    let state_key = egui::Id::new(("fxi_label_pin_state", pin_host_scope(ui), inner_id.0));
    // (scroll_offset_body, text_hash, last_body_height)
    type LabelPinState = (f32, u64, f32);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    base_font.to_bits().hash(&mut hasher);
    let cur_text_hash = hasher.finish();
    let prev: Option<LabelPinState> = ui.ctx().data(|d| d.get_temp(state_key));
    let (prev_offset, prev_hash, prev_body_h) = prev.unwrap_or((0.0, cur_text_hash, 0.0));
    let changed = (cur_text_hash != prev_hash) && !is_layout_mode;

    // ── 5. Pointer-over for wheel scroll ────────────────────────────────────
    let parent_to_global = ui.ctx().layer_transform_to_global(ui.layer_id())
        .unwrap_or(egui::emath::TSTransform::IDENTITY);
    let from_global = parent_to_global.inverse();
    let pointer_over = ui.ctx().input(|i| i.pointer.hover_pos())
        .map(|g| container_rect.contains(from_global * g))
        .unwrap_or(false);

    let mut scroll_offset_body = if changed { 0.0 } else { prev_offset };
    if pointer_over && !is_layout_mode {
        if prev_body_h > container_h / scale {
            crate::canvas::wheel::keep_wheel_from_page(ui.ctx());
        }
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        if wheel != 0.0 {
            scroll_offset_body -= wheel / scale;
        }
    }
    if !is_layout_mode {
        scroll_offset_body = pinned_touch_scroll(
            ui, state_key, container_rect, parent_to_global, scroll_offset_body, scale,
            (prev_body_h - container_h / scale).max(0.0),
        );
    }

    // Freeze one scroll value for clip + transform + scrollbar, clamped against
    // last frame's measured height — see the same step in
    // `render_remap_whole_module_impl` for why the clamp cannot wait.
    if prev_body_h > 0.0 {
        let max_prev = (prev_body_h - container_h / scale).max(0.0);
        scroll_offset_body = scroll_offset_body.clamp(0.0, max_prev);
    } else {
        scroll_offset_body = scroll_offset_body.max(0.0);
    }
    let render_scroll = scroll_offset_body;

    // ── 6. Render — visual-transform path (layout) vs layer path (lock) ─────
    let render_body = |body_ui: &mut egui::Ui, content_w: f32| -> f32 {
        body_ui.set_max_width(content_w);
        // Optional 8-direction offset outline (cheap halo) via painter.layout_no_wrap-free wrap.
        if outline_col.a() > 0 && outline_px > 0.05 {
            let origin = body_ui.cursor().min;
            let galley = body_ui.painter().layout(
                text.clone(),
                crate::settings::ui_font(base_font),
                outline_col,
                content_w,
            );
            let painter = body_ui.painter().clone();
            for (dx, dy) in [(-1.0,0.0),(1.0,0.0),(0.0,-1.0),(0.0,1.0),
                             (-1.0,-1.0),(1.0,-1.0),(-1.0,1.0),(1.0,1.0)] {
                painter.galley(
                    origin + egui::vec2(dx * outline_px, dy * outline_px),
                    galley.clone(),
                    outline_col,
                );
            }
        }
        let resp = body_ui.label(
            egui::RichText::new(&text).size(crate::settings::ui_size(base_font)).color(fill_col),
        );
        resp.rect.height().max(1.0)
    };

    let body_h: f32;
    if is_layout_mode {
        let xform = egui::emath::TSTransform::new(
            container_rect.min.to_vec2() - egui::vec2(0.0, scroll_offset_body * scale),
            scale,
        );
        let host_clip = body_clip_of_host(ui.clip_rect(), xform);
        let inner = ui.with_visual_transform(xform, |ui| {
            let body_max_rect = egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(design_w, 100_000.0),
            );
            let mut body_ui = ui.new_child(egui::UiBuilder::new().max_rect(body_max_rect));
            let visible_band = egui::Rect::from_min_size(
                egui::pos2(0.0, scroll_offset_body),
                egui::vec2(design_w, container_h / scale),
            );
            body_ui.set_clip_rect(visible_band.intersect(host_clip));
            body_ui.add_enabled_ui(false, |b| render_body(b, design_w))
                .inner
        });
        body_h = inner.inner;
    } else {
        let body_layer = egui::LayerId::new(
            // Match parent layer order — see remap_layer_id for rationale.
            ui.layer_id().order,
            egui::Id::new(("fxi_label_pin_layer", pin_host_scope(ui), inner_id.0)),
        );
        let body_max_rect = egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(design_w, 100_000.0),
        );
        let mut body_ui = ui.new_child(
            egui::UiBuilder::new().layer_id(body_layer).max_rect(body_max_rect),
        );
        let visible_band = egui::Rect::from_min_size(
            egui::pos2(0.0, render_scroll),
            egui::vec2(design_w, container_h / scale),
        );
        // Intersect with the parent UI's clip rect (parent-layer coords)
        // mapped into body-local via inverse local transform, so the
        // body_layer cannot spill outside the canvas viewport. `local_xform`
        // is the exact transform installed on the layer below.
        let parent_clip_local = ui.clip_rect();
        let local_translation = container_rect.min.to_vec2()
            - egui::vec2(0.0, render_scroll * scale);
        let local_xform = egui::emath::TSTransform::new(local_translation, scale);
        let inv_local = local_xform.inverse();
        let parent_clip_body = egui::Rect::from_min_max(
            inv_local * parent_clip_local.min,
            inv_local * parent_clip_local.max,
        );
        let final_clip = visible_band.intersect(parent_clip_body);
        body_ui.set_clip_rect(final_clip);
        body_h = render_body(&mut body_ui, design_w);

        // Settles the offset for the NEXT frame only — this frame's clip and
        // transform are already committed to `render_scroll`.
        let max_offset_body = (body_h - container_h / scale).max(0.0);

        // Scrollbar painted into body layer with Y offset so it stays on screen.
        let mut new_scroll = render_scroll.clamp(0.0, max_offset_body);
        if max_offset_body > 0.5 {
            let band_top = render_scroll;
            let band_h_body = container_h / scale;
            let sb_w_body = 6.0 / scale;
            let sb_inset_body = 1.0 / scale;
            let track_x_min = design_w - sb_w_body - sb_inset_body;
            let track_y_min = band_top + sb_inset_body;
            let track_y_max = band_top + band_h_body - sb_inset_body;
            let track_h = (track_y_max - track_y_min).max(1.0);
            let track_rect = egui::Rect::from_min_max(
                egui::pos2(track_x_min, track_y_min),
                egui::pos2(track_x_min + sb_w_body, track_y_max),
            );
            let visible_frac = (band_h_body / body_h).clamp(0.05, 1.0);
            let min_thumb_body = 14.0 / scale;
            let thumb_h = (track_h * visible_frac).max(min_thumb_body);
            let scroll_frac = (render_scroll / max_offset_body).clamp(0.0, 1.0);
            let thumb_y = track_y_min + (track_h - thumb_h) * scroll_frac;
            let thumb_rect = egui::Rect::from_min_size(
                egui::pos2(track_x_min, thumb_y),
                egui::vec2(sb_w_body, thumb_h),
            );
            let drag_id = egui::Id::new(("fxi_label_sb_drag", body_layer, inner_id.0));
            let thumb_resp = body_ui.interact(thumb_rect, drag_id, egui::Sense::click_and_drag());
            if thumb_resp.drag_started() {
                body_ui.ctx().data_mut(|d| d.insert_temp(drag_id, (render_scroll, 0.0f32)));
            }
            if thumb_resp.dragged() {
                let track_travel = (track_h - thumb_h).max(1.0);
                let body_per_track_px = max_offset_body / track_travel;
                let (start, acc) = body_ui.ctx().data(|d| d.get_temp::<(f32, f32)>(drag_id))
                    .unwrap_or((render_scroll, 0.0));
                let new_acc = acc + thumb_resp.drag_delta().y;
                body_ui.ctx().data_mut(|d| d.insert_temp(drag_id, (start, new_acc)));
                new_scroll = (start + new_acc * body_per_track_px).clamp(0.0, max_offset_body);
            }
            if thumb_resp.drag_stopped() {
                body_ui.ctx().data_mut(|d| d.remove_temp::<(f32, f32)>(drag_id));
            }
            let painter = body_ui.painter();
            painter.rect_filled(track_rect, 2.0 / scale,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 14));
            let thumb_col = if thumb_resp.dragged() {
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 180)
            } else if thumb_resp.hovered() {
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 140)
            } else {
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 90)
            };
            painter.rect_filled(thumb_rect, 2.0 / scale, thumb_col);
        }
        // Install the SAME `local_xform` the clip was derived from.
        ui.ctx().set_transform_layer(body_layer, parent_to_global * local_xform);
        ui.ctx().set_sublayer(ui.layer_id(), body_layer);

        scroll_offset_body = new_scroll;
    }

    let max_offset_body = (body_h - container_h / scale).max(0.0);
    if scroll_offset_body < 0.0 { scroll_offset_body = 0.0; }
    if scroll_offset_body > max_offset_body { scroll_offset_body = max_offset_body; }

    ui.ctx().data_mut(|d| {
        d.insert_temp::<LabelPinState>(state_key, (scroll_offset_body, cur_text_hash, body_h));
    });
}

// ── Gyro 3DOF row renderers ──────────────────────────────────────────────────

pub(crate) fn render_gyro_mode_row(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    container: egui::Vec2,
    target_family: &str,
) {
    let (cur_family, cur_axis) = snarl.get_node(inner_id)
        .map(gyro_read_family_axis)
        .unwrap_or_else(|| ("pointer".into(), "pitch_yaw".into()));
    let mut family = cur_family;
    let mut axis = cur_axis;
    let mut changed = false;
    ui.set_max_width(container.x);
    // Sized from the words themselves, at scale 1, every frame - not from last frame's
    // measurement: font sizes round to half points, so a measured row reads a little
    // differently at each scale, and with five choices and no slack the frame and the
    // row chased each other between two sizes.
    {
        let font = egui::TextStyle::Button.resolve(ui.style());
        let pad = ui.spacing().button_padding.x;
        // Each cell as wide as the longest of the modes it stands for, so picking Jason or
        // Orient doesn't resize the row.
        let word_w = |id: &str| {
            ui.painter().layout_no_wrap(super::gyro_body::gyro_axis_label(id).to_string(), font.clone(), egui::Color32::PLACEHOLDER).size().x
        };
        let words: f32 = super::gyro_body::GYRO_MODE_CELLS
            .iter()
            .map(|modes| modes.iter().map(|id| word_w(id)).fold(0.0, f32::max) + 2.0 * pad)
            .sum();
        let natural = egui::vec2(words + 2.0 * (super::gyro_body::GYRO_MODE_CELLS.len() - 1) as f32 + 4.0, ui.spacing().interact_size.y.max(18.0));
        let scale = (container.y / natural.y).min(container.x / natural.x).clamp(0.5, 4.0);
        if (scale - 1.0).abs() >= 0.02 {
            super::scale::scale_ui_style(ui, scale);
        }
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for id in super::gyro_body::gyro_mode_cells(&axis) {
            let selected = family == target_family && axis == id;
            if ui.selectable_label(selected, egui::RichText::new(super::gyro_body::gyro_axis_label(id))).clicked() {
                family = target_family.to_string();
                axis   = id.to_string();
                changed = true;
            }
        }
    });
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("family".into(), Value::String(family));
            node.params.insert("axis".into(),   Value::String(axis));
            node.params.remove("mode");
        }
    }
}

pub(crate) fn render_gyro_steering_opts_row(
    inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2,
) {
    let snap = snarl.get_node(inner_id);
    let mut exclude_y = snap.and_then(|n| n.params.get("steering_exclude_y").and_then(|v| v.as_bool())).unwrap_or(false);
    let mut strength  = snap.and_then(|n| n.params.get("recenter_strength").and_then(|v| v.as_f64())).unwrap_or(0.0) as f32;
    let mut ease      = snap.and_then(|n| n.params.get("reset_ease_in").and_then(|v| v.as_f64())).unwrap_or(0.25) as f32;
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(220.0, 22.0));
    let mut fr = [egui::Rect::NOTHING; 3];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let r = ui.checkbox(&mut exclude_y, egui::RichText::new("excl. Y"));
        fr[0] = r.rect; changed |= r.changed();
        ui.label(egui::RichText::new("re-center").weak());
        let r = ui.add(egui::DragValue::new(&mut strength).speed(0.05).range(0.0..=4.0).suffix(" /s"));
        fr[1] = r.rect; changed |= r.changed();
        ui.label(egui::RichText::new("ease").weak());
        let r = ui.add(egui::DragValue::new(&mut ease).speed(0.05).range(0.0..=2.0).suffix(" s"));
        fr[2] = r.rect; changed |= r.changed();
    });
    publish_nav_field_rects(ui, inner_id, &fr);
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("steering_exclude_y".into(), Value::Bool(exclude_y));
            node.params.remove("recenter_blend");
            node.params.insert("recenter_strength".into(),
                serde_json::Number::from_f64(strength as f64).map(Value::Number).unwrap_or(Value::Null));
            node.params.insert("reset_ease_in".into(),
                serde_json::Number::from_f64(ease as f64).map(Value::Number).unwrap_or(Value::Null));
        }
    }
}

/// Layout-pin renderer for a single lean section (left or right). Reuses
/// the same transform-layer / scaled-content / custom-scrollbar machinery
/// as Remapper's whole-module pin via `render_remap_whole_module_impl`.
/// The body callback curries `side` and forwards to `show_gyro_lean_mapping_section`.
pub(crate) fn render_gyro_lean_section_pin(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container_size: egui::Vec2,
    side: &'static str,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    panic_shortcut: &crate::app::PanicShortcut,
    bridged_parent: Option<&AutomapGlowParent<'_>>,
    is_layout_mode: bool,
) {
    let tag: &'static str = if side == "left" { "lean_l" } else { "lean_r" };
    let mappings_key = if side == "left" { "lean_left" } else { "lean_right" };
    let draft_key    = if side == "left" { "_lean_left_draft" } else { "_lean_right_draft" };

    let hash_mappings = move |n: &NodeData| -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        if let Some(arr) = n.params.get(mappings_key).and_then(|v| v.as_array()) {
            for m in arr {
                m.to_string().hash(&mut h);
                0u8.hash(&mut h);
            }
        }
        h.finish()
    };
    let hash_draft = move |n: &NodeData| -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for s in remapper_read_str_array(n, draft_key) {
            s.hash(&mut h);
            0u8.hash(&mut h);
        }
        h.finish()
    };

    render_remap_whole_module_impl(
        tag, REMAP_DESIGN_W, inner_id, ui, inner_snarl, container_size,
        live_signals, panic_shortcut, bridged_parent, is_layout_mode,
        "Lean section",
        move |id, ins, ui, sn, sigs, panic, am| {
            show_gyro_lean_mapping_section(id, ui, sn, side, ins, sigs, panic, am);
        },
        hash_mappings,
        hash_draft,
    );
}

pub(crate) fn render_gyro_lean_threshold_row(
    inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2,
) {
    let snap = snarl.get_node(inner_id);
    let mut threshold = snap.and_then(|n| n.params.get("lean_threshold").and_then(|v| v.as_f64())).unwrap_or(0.3) as f32;
    let lean_v = snap.and_then(|n| match n.extra.last_signals.get(3) { Some(Some(Signal::Float(f))) => Some(*f), _ => None }).unwrap_or(0.0);
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(180.0, 22.0));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(egui::RichText::new("Lean").weak());
        changed |= ui.add(egui::DragValue::new(&mut threshold).speed(0.02).range(0.01..=4.0)).changed();
        ui.label(egui::RichText::new(format!("({:+.2})", lean_v)).weak());
    });
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("lean_threshold".into(),
                serde_json::Number::from_f64(threshold as f64).map(Value::Number).unwrap_or(Value::Null));
        }
    }
}

pub(crate) fn render_gyro_roll_mix_row(
    inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2,
) {
    let snap = snarl.get_node(inner_id);
    let mut mix = snap.and_then(|n| n.params.get("roll_contribution").and_then(|v| v.as_f64())).unwrap_or(0.0) as f32;
    let (family, axis) = snap.map(super::gyro_body::gyro_read_family_axis).unwrap_or_else(|| ("pointer".into(), "pitch_yaw".into()));
    let pitch_yaw = axis == "pitch_yaw";
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(140.0, 22.0));
    let mut fr = [egui::Rect::NOTHING; 1];
    // Player and World take no roll mix: here they pick their sub-mode (Jason, Orient).
    if let Some(subs) = super::gyro_body::gyro_sub_modes(&axis) {
        let mut picked = None;
        let row = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for id in subs {
                if ui.selectable_label(axis == id, super::gyro_body::gyro_axis_label(id)).clicked() && axis != id {
                    picked = Some(id);
                }
            }
        });
        fr[0] = row.response.rect;
        publish_nav_field_rects(ui, inner_id, &fr);
        if let (Some(id), Some(node)) = (picked, snarl.get_node_mut(inner_id)) {
            // The family too: a patch from before the split has only the legacy `mode`.
            node.params.insert("family".into(), Value::String(family));
            node.params.insert("axis".into(), Value::String(id.into()));
            node.params.remove("mode");
        }
        return;
    }
    ui.add_enabled_ui(pitch_yaw, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(egui::RichText::new("Roll mix").weak())
                .on_hover_text(super::gyro_body::GYRO_ROLL_MIX_TIP);
            let r = ui.add(egui::DragValue::new(&mut mix).speed(0.5).range(-100.0..=100.0).suffix(" %"));
            fr[0] = r.rect; changed |= r.changed();
        });
    });
    publish_nav_field_rects(ui, inner_id, &fr);
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("roll_contribution".into(),
                serde_json::Number::from_f64(mix as f64).map(Value::Number).unwrap_or(Value::Null));
        }
    }
}

pub(crate) fn render_gyro_hold_row(
    inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2,
) {
    let mut hold = snarl.get_node(inner_id).map(super::gyro_body::gyro_read_hold).unwrap_or([0.0; 3]);
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(220.0, 22.0));
    let mut fr = [egui::Rect::NOTHING; 3];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.label(egui::RichText::new("Hold°").weak())
            .on_hover_text(super::gyro_body::GYRO_HOLD_TIP);
        for (i, lbl) in ["P", "Y", "R"].into_iter().enumerate() {
            ui.label(egui::RichText::new(lbl).weak());
            let r = ui.add(egui::DragValue::new(&mut hold[i]).speed(0.5).range(-180.0..=180.0).suffix("°"))
                .on_hover_text(super::gyro_body::GYRO_HOLD_AXIS_TIPS[i]);
            fr[i] = r.rect; changed |= r.changed();
        }
    });
    publish_nav_field_rects(ui, inner_id, &fr);
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            super::gyro_body::gyro_write_hold(node, hold);
        }
    }
}

pub(crate) fn render_gyro_edge_rows(
    inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2,
) {
    let Some(n) = snarl.get_node(inner_id) else { return };
    let mut edge = super::gyro_body::GyroEdge::read(n);
    let pointer = super::gyro_body::gyro_read_family_axis(n).0 == "pointer";
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(300.0, 92.0));
    let mut fr = [egui::Rect::NOTHING; 9];
    let changed = ui
        .add_enabled_ui(pointer, |ui| ui.vertical(|ui| edge.ui_rects(ui, inner_id, container.x, false, &mut fr)).inner)
        .inner;
    publish_nav_field_rects(ui, inner_id, &fr);
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            edge.write(node);
        }
    }
}

pub(crate) fn render_gyro_orient_source_row(
    inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2,
) {
    let Some(n) = snarl.get_node(inner_id) else { return };
    let mut source = super::gyro_body::gyro_read_orient_source(n);
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(220.0, 22.0));
    let r = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.label(egui::RichText::new("3D source:").weak());
        super::gyro_body::gyro_orient_source_buttons(ui, &mut source, false)
    });
    publish_nav_field_rects(ui, inner_id, &[r.response.rect]);
    if r.inner {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("orient_source".into(), Value::String(source.into()));
        }
    }
}

pub(crate) fn render_gyro_invert_row(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let (mut yaw, mut pitch, mut roll) = snarl.get_node(inner_id).map(|n| {
        (
            n.params.get("inv_yaw").and_then(|v| v.as_bool()).unwrap_or(false),
            n.params.get("inv_pitch").and_then(|v| v.as_bool()).unwrap_or(false),
            n.params.get("inv_roll").and_then(|v| v.as_bool()).unwrap_or(false),
        )
    }).unwrap_or_default();
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(180.0, 22.0));
    let mut fr = [egui::Rect::NOTHING; 3];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.label(egui::RichText::new("Gyr:").weak());
        let r = ui.checkbox(&mut yaw,   egui::RichText::new("yaw"));   fr[0] = r.rect; changed |= r.changed();
        let r = ui.checkbox(&mut pitch, egui::RichText::new("pitch")); fr[1] = r.rect; changed |= r.changed();
        let r = ui.checkbox(&mut roll,  egui::RichText::new("roll"));  fr[2] = r.rect; changed |= r.changed();
    });
    publish_nav_field_rects(ui, inner_id, &fr);
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("inv_yaw".into(),   Value::Bool(yaw));
            node.params.insert("inv_pitch".into(), Value::Bool(pitch));
            node.params.insert("inv_roll".into(),  Value::Bool(roll));
        }
    }
}

pub(crate) fn render_accel_invert_row(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let (mut x, mut y, mut z) = snarl.get_node(inner_id).map(|n| {
        (
            n.params.get("inv_accel_x").and_then(|v| v.as_bool()).unwrap_or(false),
            n.params.get("inv_accel_y").and_then(|v| v.as_bool()).unwrap_or(false),
            n.params.get("inv_accel_z").and_then(|v| v.as_bool()).unwrap_or(false),
        )
    }).unwrap_or_default();
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(160.0, 22.0));
    let mut fr = [egui::Rect::NOTHING; 3];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.label(egui::RichText::new("Acc:").weak());
        let r = ui.checkbox(&mut x, egui::RichText::new("X"));  fr[0] = r.rect; changed |= r.changed();
        let r = ui.checkbox(&mut y, egui::RichText::new("Y"));  fr[1] = r.rect; changed |= r.changed();
        let r = ui.checkbox(&mut z, egui::RichText::new("+Z")); fr[2] = r.rect; changed |= r.changed();
    });
    publish_nav_field_rects(ui, inner_id, &fr);
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("inv_accel_x".into(), Value::Bool(x));
            node.params.insert("inv_accel_y".into(), Value::Bool(y));
            node.params.insert("inv_accel_z".into(), Value::Bool(z));
        }
    }
}


// ── Average / Delay / DC Filter ───────────────────────────────────────────────

pub(crate) fn render_dragvalue_param(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    container: egui::Vec2,
    label: &str,
    param: &str,
    default: f32,
    speed: f64,
    range: std::ops::RangeInclusive<f32>,
    max_decimals: Option<usize>,
) {
    let cur = snarl.get_node(inner_id)
        .and_then(|n| n.params.get(param).and_then(|v| v.as_f64()))
        .unwrap_or(default as f64) as f32;
    let mut v = cur;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(120.0, 22.0));
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).weak());
        let mut dv = egui::DragValue::new(&mut v).speed(speed).range(range);
        if let Some(d) = max_decimals { dv = dv.max_decimals(d); }
        // The value box is the row's flexible element: it fills the surplus
        // width while its height (and text) tracks the scaled row metrics —
        // sizing it to the container gave a huge box with tiny text in it.
        let w = pin_flex_width(ui, container, 64.0);
        let h = ui.spacing().interact_size.y;
        if ui.add_sized([w, h], dv).changed() {
            if let (Some(node), Some(n)) = (
                snarl.get_node_mut(inner_id),
                Number::from_f64(v as f64),
            ) {
                node.params.insert(param.into(), Value::Number(n));
            }
        }
    });
}

// ── Counter ───────────────────────────────────────────────────────────────────

pub(crate) fn render_counter_mode(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let mut mode = snarl.get_node(inner_id)
        .and_then(|n| n.params.get("mode").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| "loop".to_string());
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(220.0, 22.0));
    ui.horizontal(|ui| {
        for (lbl, id) in [("Loop", "loop"), ("Limit", "limit"), ("Bounce", "bounce"), ("Unlimited", "unlimited")] {
            changed |= ui.selectable_value(&mut mode, id.to_string(), egui::RichText::new(lbl)).changed();
        }
    });
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("mode".into(), Value::String(mode));
        }
    }
}

pub(crate) fn render_counter_range_mode(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let mut normalized = snarl.get_node(inner_id)
        .and_then(|n| n.params.get("normalized").and_then(|v| v.as_bool()))
        .unwrap_or(false);
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(140.0, 22.0));
    ui.horizontal(|ui| {
        changed |= ui.selectable_value(&mut normalized, false, egui::RichText::new("Raw")).changed();
        changed |= ui.selectable_value(&mut normalized, true,  egui::RichText::new("0..1")).changed();
        if ui.small_button("↺").on_hover_text("Reset counter").clicked() {
            if let Some(node) = snarl.get_node_mut(inner_id) {
                while node.extra.aux_f32.len() < 2 { node.extra.aux_f32.push(0.0); }
                node.extra.aux_f32[0] = 0.0;
                node.extra.aux_f32[1] = 1.0;
                node.extra.aux_f32_dirty = true;
            }
        }
    });
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("normalized".into(), Value::Bool(normalized));
        }
    }
}

pub(crate) fn render_counter_step(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let mut step = snarl.get_node(inner_id)
        .and_then(|n| n.params.get("step_param").and_then(|v| v.as_f64()))
        .unwrap_or(1.0) as f32;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(120.0, 22.0));
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Step").weak());
        if ui.add(egui::DragValue::new(&mut step).speed(0.1).range(0.001..=10000.0)).changed() {
            if let (Some(node), Some(n)) = (snarl.get_node_mut(inner_id), Number::from_f64(step as f64)) {
                node.params.insert("step_param".into(), Value::Number(n));
            }
        }
    });
}

pub(crate) fn render_counter_min_max(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let (mut min_p, mut max_p, mode) = snarl.get_node(inner_id).map(|n| {
        let mn = n.params.get("min_param").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let mx = n.params.get("max_param").and_then(|v| v.as_f64()).unwrap_or(10.0) as f32;
        let md = n.params.get("mode").and_then(|v| v.as_str()).unwrap_or("loop").to_string();
        (mn, mx, md)
    }).unwrap_or((0.0, 10.0, "loop".to_string()));
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(180.0, 22.0));
    let mut fr = [egui::Rect::NOTHING; 2];
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Min").weak());
        let r = ui.add(egui::DragValue::new(&mut min_p).speed(0.1));
        fr[0] = r.rect; changed |= r.changed();
        ui.label(egui::RichText::new("Max").weak());
        let r = ui.add_enabled(mode != "unlimited", egui::DragValue::new(&mut max_p).speed(0.1));
        fr[1] = r.rect; changed |= r.changed();
    });
    publish_nav_field_rects(ui, inner_id, &fr);
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            if let Some(n) = Number::from_f64(min_p as f64) { node.params.insert("min_param".into(), Value::Number(n)); }
            if let Some(n) = Number::from_f64(max_p as f64) { node.params.insert("max_param".into(), Value::Number(n)); }
        }
    }
}

// ── Logic Delay ───────────────────────────────────────────────────────────────

pub(crate) fn render_logic_delay_mode(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let mut mode = snarl.get_node(inner_id)
        .and_then(|n| n.params.get("mode").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| "delay_false".to_string());
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(180.0, 22.0));
    ui.horizontal(|ui| {
        changed |= ui.selectable_value(&mut mode, "delay_true".into(),  egui::RichText::new("Delay ON")).changed();
        changed |= ui.selectable_value(&mut mode, "delay_false".into(), egui::RichText::new("Delay OFF")).changed();
    });
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("mode".into(), Value::String(mode));
        }
    }
}

pub(crate) fn render_logic_delay_time(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let (mut time, mut unit) = snarl.get_node(inner_id).map(|n| {
        let t = n.params.get("time").and_then(|v| v.as_f64()).unwrap_or(100.0) as f32;
        let u = n.params.get("unit").and_then(|v| v.as_str()).unwrap_or("ms").to_string();
        (t, u)
    }).unwrap_or((100.0, "ms".to_string()));
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(200.0, 22.0));
    ui.horizontal(|ui| {
        let limit = if unit == "ms" { 60_000.0 } else { 10_000.0 };
        changed |= ui.add(egui::DragValue::new(&mut time).speed(1.0).range(0.0..=limit)).changed();
        changed |= ui.selectable_value(&mut unit, "ms".into(),      egui::RichText::new("ms")).changed();
        changed |= ui.selectable_value(&mut unit, "samples".into(), egui::RichText::new("frames")).changed();
    });
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("unit".into(), Value::String(unit));
            if let Some(n) = Number::from_f64(time as f64) { node.params.insert("time".into(), Value::Number(n)); }
        }
    }
}

// ── Sample and Hold ───────────────────────────────────────────────────────────

pub(crate) fn render_sample_hold_mode(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(110.0, 22.0));
    let (rect, changed) = sample_hold_mode_row(inner_id, ui, snarl, false);
    publish_nav_field_rects(ui, inner_id, &[rect]);
    if changed {
        mark_overlay_param_write(ui.ctx());
    }
}

// ── Inverse ───────────────────────────────────────────────────────────────────

/// Unipolar toggle + its max box, pinned as one row. The max box greys out
/// while unipolar is off, same as in the node body.
pub(crate) fn render_inverse_unipolar(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let (mut unipolar, mut max) = snarl.get_node(inner_id).map(|n| {
        let u = n.params.get("unipolar").and_then(|v| v.as_bool()).unwrap_or(false);
        let m = n.params.get("unipolar_max").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
        (u, m)
    }).unwrap_or((false, 1.0));
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(170.0, 22.0));
    let mut fr = [egui::Rect::NOTHING; 2];
    ui.horizontal(|ui| {
        let r = ui.checkbox(&mut unipolar, egui::RichText::new("Unipolar"));
        fr[0] = r.rect; changed |= r.changed();
        ui.add_enabled_ui(unipolar, |ui| {
            ui.label(egui::RichText::new("max"));
            let r = ui.add(egui::DragValue::new(&mut max).speed(0.01).range(0.0..=1000.0));
            fr[1] = r.rect; changed |= r.changed();
        });
    });
    publish_nav_field_rects(ui, inner_id, &fr);
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("unipolar".into(), Value::Bool(unipolar));
            if let Some(n) = Number::from_f64(max as f64) {
                node.params.insert("unipolar_max".into(), Value::Number(n));
            }
        }
    }
}

// ── Quantize ──────────────────────────────────────────────────────────────────

pub(crate) fn render_quantize_factor(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let mut factor = snarl.get_node(inner_id)
        .and_then(|n| n.params.get("factor").and_then(|v| v.as_f64()))
        .unwrap_or(1.0) as f32;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(140.0, 22.0));
    let mut fr = [egui::Rect::NOTHING; 1];
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Factor").weak());
        let r = ui.add(egui::DragValue::new(&mut factor).speed(0.05).range(0.0..=10_000.0));
        fr[0] = r.rect;
        if r.changed() {
            if let (Some(node), Some(n)) = (snarl.get_node_mut(inner_id), Number::from_f64(factor as f64)) {
                node.params.insert("factor".into(), Value::Number(n));
            }
        }
    });
    publish_nav_field_rects(ui, inner_id, &fr);
}

pub(crate) fn render_quantize_mode(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let mut mode = snarl.get_node(inner_id)
        .and_then(|n| n.params.get("mode").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| "round".to_string());
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(200.0, 22.0));
    ui.horizontal(|ui| {
        changed |= ui.selectable_value(&mut mode, "round".into(), egui::RichText::new("Round")).changed();
        changed |= ui.selectable_value(&mut mode, "floor".into(), egui::RichText::new("Floor")).changed();
        changed |= ui.selectable_value(&mut mode, "ceil".into(),  egui::RichText::new("Ceil")).changed();
        changed |= ui.selectable_value(&mut mode, "trunc".into(), egui::RichText::new("Trunc")).changed();
    });
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("mode".into(), Value::String(mode));
        }
    }
}

// ── Vec to Deflection ─────────────────────────────────────────────────────────

pub(crate) fn render_deflection_angle_unit(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let mut degrees = snarl.get_node(inner_id)
        .and_then(|n| n.params.get("degrees").and_then(|v| v.as_bool()))
        .unwrap_or(false);
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(130.0, 22.0));
    ui.horizontal(|ui| {
        changed |= ui.selectable_value(&mut degrees, false, egui::RichText::new("0..1")).changed();
        changed |= ui.selectable_value(&mut degrees, true,  egui::RichText::new("0..360°")).changed();
    });
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("degrees".into(), Value::Bool(degrees));
        }
    }
}

// ── Oscillator ────────────────────────────────────────────────────────────────

pub(crate) fn render_oscillator_shape(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let mut shape = snarl.get_node(inner_id)
        .and_then(|n| n.params.get("shape").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| "sine".to_string());
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(180.0, 22.0));
    ui.horizontal(|ui| {
        changed |= ui.selectable_value(&mut shape, "sine".into(),     egui::RichText::new("Sine")).changed();
        changed |= ui.selectable_value(&mut shape, "triangle".into(), egui::RichText::new("Tri")).changed();
        changed |= ui.selectable_value(&mut shape, "saw".into(),      egui::RichText::new("Saw")).changed();
        changed |= ui.selectable_value(&mut shape, "square".into(),   egui::RichText::new("Sqr")).changed();
    });
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("shape".into(), Value::String(shape));
        }
    }
}

pub(crate) fn render_oscillator_freq(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let (mut freq_unit, mut freq_p) = snarl.get_node(inner_id).map(|n| {
        let u = n.params.get("freq_unit").and_then(|v| v.as_str()).unwrap_or("hz").to_string();
        let f = n.params.get("freq_param").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
        (u, f)
    }).unwrap_or(("hz".to_string(), 1.0));
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(180.0, 22.0));
    ui.horizontal(|ui| {
        changed |= ui.selectable_value(&mut freq_unit, "hz".into(), egui::RichText::new("Hz")).changed();
        changed |= ui.selectable_value(&mut freq_unit, "ms".into(), egui::RichText::new("ms")).changed();
        let (lo, hi, spd) = if freq_unit == "hz" { (0.01, 200.0, 0.1) } else { (1.0, 60_000.0, 10.0) };
        changed |= ui.add(egui::DragValue::new(&mut freq_p).speed(spd).range(lo..=hi)).changed();
    });
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("freq_unit".into(), Value::String(freq_unit));
            if let Some(n) = Number::from_f64(freq_p as f64) { node.params.insert("freq_param".into(), Value::Number(n)); }
        }
    }
}

pub(crate) fn render_oscillator_phase(inner_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, container: egui::Vec2) {
    let (mut phase_p, mut bipolar) = snarl.get_node(inner_id).map(|n| {
        let p = n.params.get("phase_param").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let b = n.params.get("bipolar").and_then(|v| v.as_bool()).unwrap_or(true);
        (p, b)
    }).unwrap_or((0.0, true));
    let mut changed = false;
    ui.set_max_width(container.x);
    apply_widget_scale(ui, container, egui::vec2(220.0, 22.0));
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Phase").weak());
        changed |= ui.add(egui::DragValue::new(&mut phase_p).speed(0.01).range(0.0..=1.0)).changed();
        ui.separator();
        changed |= ui.selectable_value(&mut bipolar, true,  egui::RichText::new("Bi")).changed();
        changed |= ui.selectable_value(&mut bipolar, false, egui::RichText::new("Uni")).changed();
    });
    if changed {
        if let Some(node) = snarl.get_node_mut(inner_id) {
            node.params.insert("bipolar".into(), Value::Bool(bipolar));
            if let Some(n) = Number::from_f64(phase_p as f64) { node.params.insert("phase_param".into(), Value::Number(n)); }
        }
    }
}

pub(crate) fn render_oscillator_preview(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    container: egui::Vec2,
) {
    let (shape, phase_p, bipolar) = snarl.get_node(inner_id).map(|n| {
        let s = n.params.get("shape").and_then(|v| v.as_str()).unwrap_or("sine").to_string();
        let p = n.params.get("phase_param").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let b = n.params.get("bipolar").and_then(|v| v.as_bool()).unwrap_or(true);
        (s, p, b)
    }).unwrap_or(("sine".to_string(), 0.0, true));

    let avail = egui::vec2(container.x.max(40.0), container.y.max(20.0));
    let (rect, _) = ui.allocate_exact_size(avail, egui::Sense::hover());
    if !ui.is_rect_visible(rect) { return; }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, crate::settings::tinted_gray(18));
    let zero_y = if bipolar { rect.center().y } else { rect.bottom() };
    painter.line_segment(
        [egui::pos2(rect.left(), zero_y), egui::pos2(rect.right(), zero_y)],
        egui::Stroke::new(0.5_f32, crate::settings::tinted_gray(55)),
    );
    let n = 128usize;
    let pts: Vec<egui::Pos2> = (0..=n).map(|i| {
        let t = i as f32 / n as f32;
        let phase = (t + phase_p).rem_euclid(1.0);
        let v = {
            let raw = flexinput_engine::osc_sample(&shape, phase);
            if bipolar { raw } else { (raw + 1.0) * 0.5 }
        };
        let x = rect.left() + t * rect.width();
        let y = if bipolar {
            rect.center().y - v * rect.height() * 0.45
        } else {
            rect.bottom() - v * rect.height() * 0.9
        };
        egui::pos2(x, y.clamp(rect.top(), rect.bottom()))
    }).collect();
    painter.add(egui::Shape::line(pts, egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(100, 180, 255))));
}





/// Estimate the device-source body width using small-text label measurement,
/// matching the styling that `show_input` / `show_output` use. Padding
/// constants are intentionally **small** so the header chip lands just
/// inside the body's right edge rather than pushing the body wider.
pub(crate) fn estimate_device_body_width(ui: &egui::Ui, node: &NodeData) -> f32 {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let measure = |s: &str| ui.painter()
        .layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE)
        .size().x;
    let in_w  = node.inputs.iter().map(|p| measure(&p.name)).fold(0.0_f32, f32::max);
    let out_w = node.outputs.iter()
        .filter(|p| p.name != "Auto-Map")
        .map(|p| measure(&p.name)).fold(0.0_f32, f32::max);
    // snarl: pin_size = interact_size.y * 0.6 (~11 px), so each side reserves
    // pin_size + label. Inner gap ≈ item_spacing.x. Underestimate by a few
    // pixels so we never push the body wider than it naturally wants.
    let pin_size = ui.spacing().interact_size.y * 0.6;
    let gap      = ui.spacing().item_spacing.x;
    in_w + out_w + pin_size * 2.0 + gap
}

#[cfg(test)]
mod pinnable_element_tests {
    use super::is_pinnable_element;

    #[test]
    fn everything_exposable_is_pinnable() {
        // Interactive controls AND pure displays alike can be pinned to the config
        // overlay (displays as a static reference). The pick source is already
        // limited to registered exposable elements, so the gate is permissive.
        for (m, e) in [
            // Interactive.
            ("module.knob", "value"),
            ("module.response_curve", "curve"),
            ("module.remapper", "whole_module"),
            ("module.touch_zones", "cards"),
            // Reference displays.
            ("display.controller3d", "viewer"),
            ("display.oscilloscope", "display"),
            ("module.svg", "image"),
            ("module.audio_stream_haptics", "asth_scope"),
        ] {
            assert!(is_pinnable_element(m, e), "{m}/{e} should be pinnable");
        }
    }
}

/// The real pinned list, the way Easy mode hosts it: a page around it reading the same
/// fingers and the same wheel. Remapper stands in for everything built on the same
/// whole-module pin. JSM isn't: its boxes are the plain scroll areas tested last.
#[cfg(test)]
mod scroll_ownership_tests {
    use super::*;
    use crate::touch::tests::{finger_down, finger_move, finger_up, input, other_finger};
    use crate::touch::{finger_scroll, ScrollRank};
    use egui::{pos2, vec2, Event, TouchPhase};

    const ON_LIST: egui::Pos2 = pos2(200.0, 100.0);
    const OFF_LIST: egui::Pos2 = pos2(600.0, 600.0);

    struct Rig {
        ctx: egui::Context,
        snarl: Snarl<NodeData>,
        id: NodeId,
        time: f64,
        page_dy: f32,
        list_offset: f32,
    }

    impl Rig {
        fn new(cards: usize) -> Self {
            let mut params = std::collections::HashMap::new();
            let card = serde_json::json!({ "in": ["btn_south"], "out": ["btn_east"] });
            params.insert("mappings".to_string(), Value::Array(vec![card; cards]));
            let mut snarl = Snarl::new();
            let id = snarl.insert_node(egui::Pos2::ZERO, NodeData {
                module_id: "module.remapper".to_string(),
                display_name: "Remapper".to_string(),
                category: "AutoMap".to_string(),
                inputs: vec![],
                outputs: vec![],
                params,
                subpatch: None,
                extra: Default::default(),
            });
            let mut rig = Rig {
                ctx: egui::Context::default(),
                snarl,
                id,
                time: 0.0,
                page_dy: 0.0,
                list_offset: 0.0,
            };
            for _ in 0..5 {
                rig.frame(vec![]);
            }
            rig
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 1.0 / 30.0;
            let mut raw = input(self.time, events);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0));
            raw.screen_rect = Some(screen);
            let Rig { ctx, snarl, id, page_dy, list_offset, .. } = self;
            let signals = std::collections::HashMap::new();
            let panic = crate::app::PanicShortcut::default();
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    *page_dy = finger_scroll(
                        ui.ctx(), egui::Id::new("page"), screen, ui.layer_id(),
                        ScrollRank::Page, true,
                    );
                    let key = remap_pin_state_id(ui, *id, "remapper");
                    render_remapper_whole_module(
                        // Tall enough for one card under the action row, so `Rig::new(1)` is
                        // a list with nothing to scroll.
                        *id, ui, snarl, vec2(400.0, 260.0), &signals, &panic, None, false,
                    );
                    *list_offset = ui.ctx().data(|d| d.get_temp::<RemapPinState>(key))
                        .map_or(0.0, |state| state.0);
                });
            });
        }
    }

    /// The action row's rects (global), as the body published them last frame.
    fn action_rects(r: &Rig) -> Vec<egui::Rect> {
        let vp = r.ctx.viewport_id();
        r.ctx
            .data(|d| d.get_temp::<(u64, Vec<egui::Rect>)>(egui::Id::new(("gp_nav_action_rects", vp, r.id.0, "mappings"))))
            .map(|(_, rects)| rects)
            .unwrap_or_default()
    }

    // Pinned whole, the Learn / MIDI / Choose / Add row stays at the top of the pin while
    // the cards scroll under it: a list scrolled to its end has moved, the row hasn't.
    #[test]
    fn the_action_row_stays_put_while_the_cards_scroll() {
        let mut r = Rig::new(40);
        let before = action_rects(&r);
        assert!(!before.is_empty(), "the action row published its buttons");
        for _ in 0..30 {
            r.frame(vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -120.0),
                modifiers: Default::default(),
            }, Event::PointerMoved(ON_LIST)]);
        }
        assert!(r.list_offset > 200.0, "the list scrolled: {}", r.list_offset);
        let after = action_rects(&r);
        assert_eq!(before.len(), after.len());
        for (b, a) in before.iter().zip(&after) {
            assert!((b.top() - a.top()).abs() < 0.5, "the row moved: {b:?} -> {a:?}");
        }
    }

    #[test]
    fn a_finger_on_a_list_that_can_scroll_moves_only_the_list() {
        let mut r = Rig::new(40);
        r.frame(finger_down(ON_LIST));
        let mut last = r.list_offset;
        for step in 1..=6 {
            r.frame(finger_move(ON_LIST - vec2(0.0, step as f32 * 15.0)));
            assert_eq!(r.page_dy, 0.0, "step {step}");
            assert!(r.list_offset >= last, "step {step}");
            last = r.list_offset;
            // A frame the finger doesn't move on must not hand it to the page.
            r.frame(vec![]);
            assert_eq!(r.page_dy, 0.0, "still, step {step}");
        }
        assert!(last > 10.0, "the list scrolled: {last}");
    }

    #[test]
    fn a_list_at_its_end_keeps_the_finger() {
        let mut r = Rig::new(40);
        r.frame(finger_down(ON_LIST));
        // Downwards: already at its top, with nowhere to go.
        for step in 1..=4 {
            r.frame(finger_move(ON_LIST + vec2(0.0, step as f32 * 15.0)));
            assert_eq!(r.page_dy, 0.0);
            assert_eq!(r.list_offset, 0.0);
        }
    }

    #[test]
    fn a_second_finger_scrolls_the_page_around_the_list() {
        let mut r = Rig::new(40);
        r.frame(finger_down(ON_LIST));
        r.frame(other_finger(TouchPhase::Start, OFF_LIST));
        r.frame(finger_move(ON_LIST - vec2(0.0, 30.0)));
        assert_eq!(r.page_dy, 0.0);
        let offset = r.list_offset;
        assert!(offset > 0.0);
        r.frame(other_finger(TouchPhase::Move, OFF_LIST - vec2(0.0, 30.0)));
        assert_eq!(r.page_dy, -30.0);
        assert_eq!(r.list_offset, offset, "the list stays put");
    }

    #[test]
    fn a_list_with_nothing_to_scroll_leaves_the_finger_to_the_page() {
        let mut r = Rig::new(1);
        r.frame(finger_down(ON_LIST));
        r.frame(finger_move(ON_LIST - vec2(0.0, 30.0)));
        assert_eq!(r.page_dy, -30.0);
        assert_eq!(r.list_offset, 0.0);
        r.frame(finger_up(ON_LIST - vec2(0.0, 30.0)));
    }

    /// A JSM box scrolls by itself, as egui's scroll areas do: it takes the drag, so the
    /// page around it stays put. With nothing to scroll it takes nothing.
    #[test]
    fn a_jsm_scroll_box_keeps_its_finger_from_the_page() {
        for (lines, box_scrolls) in [(100, true), (2, false)] {
            let ctx = egui::Context::default();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0));
            let at = pos2(100.0, 60.0);
            let (mut page_dy, mut offset) = (0.0_f32, 0.0_f32);
            let mut frame = |t: f64, events: Vec<Event>| {
                let mut raw = input(t, events);
                raw.screen_rect = Some(screen);
                let _ = ctx.run(raw, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        page_dy = finger_scroll(
                            ui.ctx(), egui::Id::new("page"), screen, ui.layer_id(),
                            ScrollRank::Page, true,
                        );
                        let out = crate::canvas::wheel::scrolling_body(
                            ui,
                            egui::Id::new("jsm_box"),
                            egui::ScrollArea::vertical().max_height(200.0).auto_shrink([false, false]),
                            |ui| {
                                for n in 0..lines {
                                    ui.label(format!("line {n}"));
                                }
                            },
                        );
                        offset = out.state.offset.y;
                    });
                });
                (page_dy, offset)
            };
            frame(0.0, vec![]);
            frame(0.03, vec![]);
            frame(0.06, finger_down(at));
            frame(0.09, finger_move(at - vec2(0.0, 20.0)));
            let (page, scrolled) = frame(0.12, finger_move(at - vec2(0.0, 50.0)));
            if box_scrolls {
                assert_eq!(page, 0.0);
                assert!(scrolled > 0.0, "{scrolled}");
            } else {
                assert_eq!(page, -30.0);
                assert_eq!(scrolled, 0.0);
            }
        }
    }

    /// The wheel goes the same way: the list alone, over a list that can scroll.
    #[test]
    fn the_wheel_over_a_list_is_the_lists_alone() {
        let mut r = Rig::new(40);
        let wheel_has = |r: &mut Rig, at: egui::Pos2| {
            r.frame(vec![Event::PointerMoved(at)]);
            r.frame(vec![]);
            let ctx = r.ctx.clone();
            let mut kept = false;
            let raw = input(r.time + 1.0 / 30.0, vec![]);
            let _ = ctx.run(raw, |ctx| kept = crate::canvas::wheel::widget_has_wheel(ctx));
            kept
        };
        assert!(wheel_has(&mut r, ON_LIST));
        let mut r = Rig::new(40);
        assert!(!wheel_has(&mut r, OFF_LIST));
        let mut r = Rig::new(1);
        assert!(!wheel_has(&mut r, ON_LIST), "nothing to scroll: the page's");
    }
}

/// The stop of whole-module widget `inner` the pad is on - its field, or its part whole - on
/// the screen, while it's on one, as drawn in the viewport `ctx` is drawing.
pub(crate) fn module_part_focus_rect(ctx: &egui::Context, inner: usize) -> Option<egui::Rect> {
    let (at, part, field, _): (u64, String, Option<usize>, bool) = ctx.data(|d| d.get_temp(super::module_part_focus_id(inner)))?;
    if !crate::widgets::nav_pass_matches(ctx, at) {
        return None;
    }
    let viewport = ctx.viewport_id();
    let (_, parts): (u64, Vec<super::ModulePart>) = ctx.data(|d| d.get_temp(super::module_parts_id(inner, viewport)))?;
    let part = parts.into_iter().find(|p| p.element == part)?;
    field
        .and_then(|k| part.fields.get(k).copied())
        .filter(|r| r.is_finite() && r.is_positive())
        .or(Some(part.rect))
}
