//! The context-sensitive gamepad button legend: which hints apply to the
//! current nav state, and the bottom bar that renders them.

use super::*;

impl FlexInputApp {

    /// Context-sensitive button legend for the current gamepad-nav state.
    /// Returns ordered `(glyphs, label)` hints, where `glyphs` is one or more
    /// gamepad pin ids drawn side-by-side before the label (e.g. LS + D-pad for
    /// "Navigate", LB + RB for "Tab"). Directional helpers (`hint_move`,
    /// `hint_horiz`, `hint_vert`) bundle the stick + matching D-pad glyphs.
    pub(crate) fn gp_legend_hints(&self) -> Vec<(Vec<&'static str>, &'static str)> {
        use crate::gamepad_nav::EditLevel;

        // Stick + D-pad bundles so both navigation methods are advertised.
        // `_move` uses the all-direction glyphs; `_horiz`/`_vert` use the
        // axis-specific (both-arrows) glyphs.
        let hint_move  = || vec!["left_stick", "dpad"];                       // any direction
        let hint_horiz = || vec!["left_stick_horizontal", "dpad_horizontal"]; // left/right axis
        let hint_vert  = || vec!["left_stick_vertical", "dpad_vertical"];     // up/down axis

        // Modal contexts take priority over the sub-patch edit level.
        if self.gamepad_nav.kbm_picker_open {
            // One board, three jobs: appending to an output chord, naming a key
            // for a config, or typing. The bar has to say which.
            use crate::gamepad_nav::PickerUse;
            let tabs = self.picker_tabs().len() > 1;
            let tab = |v: &mut Vec<(Vec<&'static str>, &'static str)>| {
                if tabs { v.push((vec!["btn_lb", "btn_rb"], "Tab")); }
            };
            return match self.gamepad_nav.kbm_picker_use {
                // The chord list above the board has the focus.
                PickerUse::Chord if self.gamepad_nav.kbm_picker_list.is_some() => {
                    use crate::kbm_picker::ChordElem;
                    let timed = self.picker_side_timed();
                    let elems = self.picker_chord().elems(timed);
                    let at = self.gamepad_nav.kbm_picker_list
                        .map(|k| k.min(self.picker_list_stops().saturating_sub(1)))
                        .and_then(|k| elems.get(k).copied());
                    let fine = self.gamepad_nav.fine_increment;
                    let mut v = vec![(hint_horiz(), "Move")];
                    match at {
                        // "+ Gap", past the last element.
                        None => {
                            v.push((vec!["btn_south"], "Add gap"));
                        }
                        Some(e) => {
                            if timed {
                                let flick = matches!(e, ChordElem::Item(i) if self.picker_chord().flick_at(i).is_some());
                                v.push((hint_vert(), match e {
                                    ChordElem::Gap(_) => "Gap time",
                                    ChordElem::Item(_) if flick => "Turn",
                                    ChordElem::Item(_) => "Duration (below min: input's)",
                                }));
                                if flick {
                                    v.push((vec!["left_trigger"], "Hold: Up / Down sets its time"));
                                }
                                v.push((vec!["btn_west"], if fine { "Fine: on" } else { "Fine" }));
                            }
                            v.push((vec!["btn_north"], "Delete"));
                            if timed { v.push((vec!["right_trigger"], "Gap after")); }
                        }
                    }
                    // South is "Add gap" on "+ Gap", and back elsewhere.
                    v.push((if at.is_some() { vec!["btn_south", "btn_east"] } else { vec!["btn_east"] },
                        "Back to board"));
                    v
                }
                PickerUse::Chord if self.picker_tab() == crate::kbm_picker::PickerTab::Midi => {
                    let mut v = vec![(hint_vert(), "Row"), (hint_horiz(), "Change")];
                    tab(&mut v);
                    v.push((vec!["btn_south"], "Add"));
                    v.push((vec!["btn_north"], "Clear"));
                    if self.picker_has_both_stages() {
                        v.push((vec!["btn_west"], "Input / output"));
                    }
                    v.push((vec!["btn_east"], "Done"));
                    v
                }
                PickerUse::Chord => {
                    let mut v = vec![(hint_move(), "Move")];
                    tab(&mut v);
                    v.push((vec!["btn_south"], "Add"));
                    v.push((vec!["btn_north"], "Clear"));
                    if self.picker_has_both_stages() {
                        v.push((vec!["btn_west"], "Input / output"));
                    }
                    if self.picker_side_timed() {
                        v.push((vec!["right_trigger"], "Gap"));
                    }
                    if self.picker_list_stops() > 0 {
                        v.push((vec!["dpad_up"], "Past the top: edit list"));
                    }
                    v.push((vec!["btn_east"], "Done"));
                    v
                }
                PickerUse::JsmName => {
                    let mut v = vec![(hint_move(), "Move")];
                    tab(&mut v);
                    if self.gamepad_nav.kbm_slot == crate::gamepad_nav::JsmSlot::Neither {
                        v.push((vec!["btn_south", "left_stick_vertical"], "Hold: number"));
                    } else {
                        v.push((vec!["btn_south"], "Insert name"));
                    }
                    v.push((vec!["btn_west"], "Type instead"));
                    v.push((vec!["btn_east"], "Cancel"));
                    v
                }
                PickerUse::Text => {
                    let mut v = vec![(hint_move(), "Move")];
                    tab(&mut v);
                    v.push((vec!["btn_south"], "Type"));
                    v.push((vec!["btn_west"], "Caps"));
                    v.push((vec!["btn_north"], "Done"));
                    v.push((vec!["btn_east"], "Cancel"));
                    v
                }
            };
        }
        if self.gamepad_nav.settings_open {
            // While a shortcut row is learning, the panel is listening for a
            // combo — show the capture hints (release to bind, East to abort).
            if self.gamepad_nav.chord_learn.is_some() {
                return vec![
                    (vec![], "Hold a 2+ button combo, release to bind"),
                    (vec!["btn_east"], "Press alone: cancel"),
                ];
            }
            return vec![
                (hint_vert(), "Move"),
                (vec!["btn_south"], if self.gamepad_nav.settings_editing { "Apply" } else { "Edit" }),
                (hint_horiz(), "Adjust"),
                (vec!["btn_west"], "Fine"),
                (vec!["btn_north"], "Clear shortcut"),
                (vec!["btn_east"], "Close"),
            ];
        }
        if self.gamepad_nav.alt_tab_active {
            return vec![
                (vec!["right_stick"], "Switch window"),
                (vec!["btn_back"], "Release to commit"),
            ];
        }
        if self.gamepad_nav.preset_nav_open {
            return vec![
                (hint_move(), "Move"),
                (vec!["btn_south"], "Apply preset"),
                (vec!["btn_start"], "Close"),
            ];
        }
        if self.gamepad_nav.press_mode_open {
            return vec![
                (hint_vert(), "Move"),
                (vec!["btn_south"], "Apply"),
                (vec!["btn_east"], "Cancel"),
            ];
        }
        if let Some(m) = &self.gamepad_nav.midi_modal {
            let mut v = vec![(hint_vert(), "Row"), (hint_horiz(), "Change")];
            match m.purpose {
                crate::canvas::viewer::MidiModalPurpose::JsmInsert { .. } => {
                    v.push((vec!["btn_south"], "Insert"))
                }
                _ => {}
            }
            v.push((vec!["btn_east"], "Close"));
            return v;
        }
        if self.gamepad_nav.left_edit.is_some() {
            return vec![
                (hint_horiz(), "Adjust"),
                (vec!["btn_west"], "Fine"),
                (vec!["btn_north"], "Reset"),
                (vec!["btn_east"], "Done"),
            ];
        }

        // A selected JSM editor takes the bumpers for its own panes, so the bar
        // must stop offering them as tab switching — a legend that names a
        // shortcut the widget has taken is worse than no legend. (An editor that is a
        // stop of a module pinned whole has no panes: its faders are stops of their own.)
        let jsm = self.nav_jsm_editor_selected();
        let jsm_bumpers = self.nav_jsm_takes_bumpers();
        // Select splits or joins the focused JSM fader's pair where it can, instead of Alt-Tab.
        let select = match self.nav_jsm_pair_action() {
            Some("Split") => "Split H / V",
            Some(_) => "Join H / V",
            None => "Alt-Tab",
        };
        match self.gamepad_nav.edit_level {
            EditLevel::Widget => {
                let mut v = vec![
                    (hint_move(), "Navigate"),
                    (vec!["right_stick"], "Cursor"),
                    (vec!["btn_south", "right_trigger"], "Select / Edit"),
                    (vec!["btn_north"], "Show/Hide devices"),
                    if jsm_bumpers {
                        (vec!["btn_lb", "btn_rb"], "Edit / Tune")
                    } else if self.easy_layout_has_tabs() {
                        (vec!["btn_lb", "btn_rb"], "Tab")
                    } else {
                        // No layout tabs here: LB / RB do nothing to offer.
                        (vec![], "")
                    },
                    (vec!["btn_start"], "Presets"),
                    (vec!["btn_start"], "Hold: Settings"),
                    (vec!["btn_back"], select),
                    (vec!["btn_ls"], "Undo"),
                    (vec!["btn_rs"], "Redo"),
                ];
                v.retain(|(keys, _)| !keys.is_empty());
                // On a device card whose pad has a gyro.
                if self.gamepad_nav.left_gyro_card.is_some() {
                    v.insert(3, (vec!["btn_west"], "Calibrate gyro"));
                }
                v
            }
            EditLevel::Editing => {
                // Row-type (multi-field) widgets split the axes: horizontal =
                // select field, vertical = adjust value. Single-value widgets
                // (knob / constant) adjust on any direction.
                let multi = self.nav_driving_outer_id()
                    .map(|o| matches!(self.nav_selected_kind(o),
                        NavWidgetKind::MultiField))
                    .unwrap_or(false);
                if jsm && self.gamepad_nav.jsm_list_open {
                    // A panel drawn over the editor, so the bar is the panel's:
                    // the editor's own buttons all mean something else until it
                    // closes, and showing them would be a legend for a screen
                    // you cannot see.
                    return vec![
                        (hint_vert(), "Pick"),
                        (vec!["left_trigger", "right_trigger"], "Group"),
                        (vec!["btn_south"], "Insert"),
                        (vec!["btn_east"], "Close"),
                    ];
                }
                if jsm {
                    // Its own axes: the faders are a column, so up/down walks
                    // them and left/right adjusts — the opposite of every other
                    // multi-field row, which is a row.
                    let pane = self.gamepad_nav.jsm_pane;
                    let moving = match pane {
                        crate::gamepad_nav::JsmPane::Text => "Move cursor",
                        crate::gamepad_nav::JsmPane::Tune => "Pick setting",
                    };
                    let mut hints = vec![
                        (hint_vert(), moving),
                        (hint_horiz(), match pane {
                            crate::gamepad_nav::JsmPane::Text => "Token",
                            crate::gamepad_nav::JsmPane::Tune => "Adjust",
                        }),
                        (vec!["left_trigger", "right_trigger"], "Config tab"),
                    ];
                    if jsm_bumpers {
                        hints.insert(2, (vec!["btn_lb", "btn_rb"], "Edit / Tune"));
                    }
                    // The two panes do different things with the face buttons,
                    // so the bar shows the pane's own, not a union that is half
                    // wrong wherever you are.
                    match pane {
                        crate::gamepad_nav::JsmPane::Text => {
                            // South is the editor's modifier, so its four verbs
                            // share a row each rather than a union nobody can
                            // read. The axis glyphs keep each to two icons.
                            hints.push((vec!["btn_west"], "List"));
                            hints.push((vec!["btn_north"], "Keyboard"));
                            // Only on a value that has words to step through.
                            if self.nav_jsm_value_has_options() {
                                hints.push((vec!["btn_back"], "Next option"));
                                hints.push((vec!["btn_south", "btn_back"], "Hold+tap: previous"));
                            }
                            hints.push((vec!["btn_south", "btn_west"], "Hold+tap: delete"));
                            hints.push((vec!["btn_south", "dpad"], "Hold: slot / line"));
                            hints.push((
                                vec!["btn_south", "left_stick_vertical"],
                                "Hold: number",
                            ));
                        }
                        crate::gamepad_nav::JsmPane::Tune => {
                            hints.push((vec!["btn_west"], "Fine"));
                            hints.push((vec!["btn_north"], "Reset"));
                            // Only on a setting that takes a pair: a legend
                            // offering Select where it does nothing is a lie.
                            if let Some(act) = self.nav_jsm_pair_action() {
                                hints.push((vec!["btn_back"], if act == "Split" {
                                    "Split H / V"
                                } else {
                                    "Join H / V"
                                }));
                            }
                        }
                    }
                    hints.push((vec!["btn_east"], "Back"));
                    hints
                } else if multi {
                    vec![
                        (hint_horiz(), "Select field"),
                        (hint_vert(), "Adjust"),
                        (vec!["btn_south"], "Confirm"),
                        (vec!["btn_west"], "Fine"),
                        (vec!["btn_north"], "Reset"),
                        (vec!["btn_east"], "Back"),
                    ]
                } else {
                    vec![
                        (hint_move(), "Adjust"),
                        (vec!["btn_south"], "Confirm"),
                        (vec!["btn_west"], "Fine"),
                        (vec!["btn_north"], "Reset"),
                        (vec!["btn_east"], "Back"),
                    ]
                }
            }
            EditLevel::CurveDots => vec![
                (hint_move(), "Pick dot"),
                (vec!["btn_south"], "Edit dot"),
                (vec!["right_trigger"], "Add dot"),
                (vec!["left_trigger"], "Delete dot"),
                (vec!["btn_east"], "Back"),
            ],
            EditLevel::CurveDot => vec![
                (hint_move(), "Move dot"),
                (vec!["btn_north"], "Hold: bend"),
                (vec!["btn_west"], "Fine"),
                (vec!["btn_east"], "Back"),
            ],
            EditLevel::RemapScroll => {
                let mut v = vec![
                    (hint_move(), "Navigate"),
                    (vec!["btn_south"], "Select / Enter"),
                    (vec!["btn_north"], "Reset card"),
                    (vec!["btn_west"], "Delete card"),
                    (vec!["left_trigger", "right_trigger"], "Filter"),
                    (vec!["btn_lb", "btn_rb"], "Buttons / cards"),
                    (vec!["btn_east"], "Back"),
                ];
                self.legend_card_list_extras(&mut v, 2);
                v
            }
            EditLevel::RemapMove => vec![
                (hint_vert(), "Move card"),
                (vec!["btn_south"], "Edit card"),
                (vec!["btn_east"], "Done"),
            ],
            EditLevel::RemapCard => {
                let mut v = vec![
                    (hint_horiz(), "Field"),
                    (hint_vert(), "Adjust"),
                    (vec!["btn_south"], "Toggle / Open"),
                    (vec!["btn_north"], "Reset card"),
                    (vec!["btn_east"], "Back"),
                ];
                self.legend_card_list_extras(&mut v, 3);
                v
            }
            EditLevel::TzLines if self.nav_driving_outer_id().is_some_and(|o| self.nav_is_area(o)) => {
                use crate::gamepad_nav::TzFocus;
                let mut v = vec![(hint_move(), "Walk cells/borders")];
                match self.gamepad_nav.tz_focus {
                    TzFocus::Border => {
                        v.push((vec!["btn_south"], "Grab"));
                        v.push((vec!["btn_north"], "Centre"));
                        v.push((vec!["btn_west"], "Remove"));
                        v.push((vec!["right_trigger"], "Gradient"));
                    }
                    _ => {
                        v.push((vec!["right_trigger"], "Split across"));
                        v.push((vec!["left_trigger"], "Split along"));
                    }
                }
                v.push((vec!["btn_east"], "Back"));
                v
            }
            EditLevel::TzLines => {
                // The spatial walk alternates zone ↔ border/seam; the hints track
                // what's currently focused. Add/remove/divide only in mapping mode.
                use crate::gamepad_nav::TzFocus;
                let mapping = self.nav_driving_outer_id()
                    .and_then(|o| self.nav_selected_inner_node(o).map(|i| self.tz_is_mapping(o, i)))
                    .unwrap_or(false);
                let split = self.nav_driving_outer_id()
                    .and_then(|o| self.nav_selected_inner_node(o).map(|i| self.tz_n_fields(o, i) > 1))
                    .unwrap_or(false);
                let mut v = vec![(hint_move(), "Walk zones/borders")];
                match self.gamepad_nav.tz_focus {
                    TzFocus::Zone(_) => {
                        // Divide works in both modes (mapping subdivides the zone;
                        // ports inserts a grid cut through its band).
                        v.push((vec!["left_trigger", "right_trigger"], "Divide zone"));
                    }
                    TzFocus::Border => {
                        v.push((vec!["btn_south"], "Grab"));
                        v.push((vec!["btn_north"], "Recenter"));
                        if mapping { v.push((vec!["btn_west"], "Remove")); }
                    }
                    TzFocus::Seam => {
                        v.push((vec!["btn_south"], "Rotate ring"));
                    }
                }
                if split { v.push((vec!["btn_lb", "btn_rb"], "Pad")); }
                v.push((vec!["btn_east"], "Back"));
                v
            }
            EditLevel::TzGrab => {
                if matches!(self.gamepad_nav.tz_focus, crate::gamepad_nav::TzFocus::Seam) {
                    vec![
                        (hint_move(), "Rotate"),
                        (vec!["btn_south"], "Done"),
                        (vec!["btn_east"], "Done"),
                    ]
                } else if self.nav_driving_outer_id().is_some_and(|o| self.nav_is_area(o)) {
                    vec![
                        (hint_move(), "Move border"),
                        (vec!["btn_north"], "Centre"),
                        (vec!["btn_south"], "Drop"),
                        (vec!["btn_east"], "Drop"),
                    ]
                } else {
                    vec![
                        (hint_move(), "Move line"),
                        (vec!["btn_north"], "Recenter"),
                        (vec!["btn_south"], "Drop"),
                        (vec!["btn_east"], "Drop"),
                    ]
                }
            }
            EditLevel::TzCards => {
                // Two-row nav (actions + cards + optional curve), mirroring the
                // Remapper. West/LT-RT only shown when relevant.
                let ids = self.nav_driving_outer_id()
                    .and_then(|o| self.nav_selected_inner_node(o).map(|i| (o, i)));
                let has_mouse = ids.map(|(o, i)| self.nav_tz_has_mouse_card(o, i)).unwrap_or(false);
                let has_analog = ids.map(|(o, i)| self.nav_tz_has_analog_card(o, i)).unwrap_or(false);
                let mut v = vec![
                    (hint_move(), "Navigate"),
                    (vec!["btn_south"], "Select / Enter"),
                    (vec!["btn_west"], "Delete card"),
                    (vec!["btn_lb", "btn_rb"], "Zone"),
                ];
                self.legend_card_list_extras(&mut v, 2);
                // LT/RT cycles/nudges whichever value row is focused (tp_mode or
                // mouse_speed); show the hint when either exists.
                if has_analog { v.push((vec!["left_trigger", "right_trigger"], "Touchpad mode")); }
                if has_mouse { v.push((vec!["left_trigger", "right_trigger"], "Mouse speed")); }
                v.push((vec!["btn_east"], "Back"));
                v
            }
        }
    }

    /// A card list's own hints, inserted at `at`: holding South on a card to
    /// pick it up, and Select / Start opening the picker on whichever sides its
    /// cards have (`nav_card_picker_hints`).
    fn legend_card_list_extras(&self, v: &mut Vec<(Vec<&'static str>, &'static str)>, at: usize) {
        let (input, output) = self.nav_card_picker_hints();
        let mut extra = Vec::new();
        if self.nav_cards_on_card() {
            extra.push((vec!["btn_south"], "Hold: Move card"));
        }
        if let Some(text) = input {
            extra.push((vec!["btn_back"], text));
        }
        if let Some(text) = output {
            extra.push((vec!["btn_start"], text));
        }
        let at = at.min(v.len());
        v.splice(at..at, extra);
    }

    /// Resolve the active Easy sub-patch outer node id (the `subpatch` node in
    /// the active tab), if any. Used by the legend to inspect the selected
    /// widget kind.
    pub(crate) fn nav_active_outer_id(&self) -> Option<egui_snarl::NodeId> {
        let tab = self.tabs.get(self.active_tab)?;
        crate::easy::subpatches::shown(&tab.canvas.snarl, tab.easy_state.shown)
    }

    /// Legend hint groups for the CONFIG OVERLAY, pre-rasterized to controller
    /// icons so the overlay (a separate viewport, drawn without `&self`) can
    /// paint the SAME bar as Easy mode. While editing a pin the shared
    /// `gp_legend_hints` already returns the right per-state hints (CurveDots,
    /// Editing…); at focus level we show config-specific move/select hints. Empty
    /// when no nav-enabled pad is driving. Each group is `(glyphs, label)`.
    pub(crate) fn config_legend_specs(
        &self,
        ctx: &egui::Context,
    ) -> Vec<(Vec<crate::config_overlay::ConfigGlyph>, String)> {
        use crate::config_overlay::ConfigGlyph;
        let Some(dev) = self.gamepad_nav.active_dev.clone() else { return Vec::new(); };
        let skin = crate::canvas::remapper_icons::skin_from_device_id(&dev);
        let editing = self.gamepad_nav.edit_level != crate::gamepad_nav::EditLevel::Widget;
        let hints: Vec<(Vec<&'static str>, &'static str)> =
            if editing {
                // Editing a pin: reuse the shared per-state hints verbatim.
                self.gp_legend_hints()
            } else {
                // Focus level: move between pins, cursor-pick, enter, exit.
                vec![
                    (vec!["left_stick", "dpad"], "Move"),
                    (vec!["right_stick"], "Cursor"),
                    (vec!["btn_south", "right_trigger"], "Select / Edit"),
                    (vec!["btn_east"], "Exit edit"),
                    (vec!["btn_back"], match self.nav_jsm_pair_action() {
                        Some("Split") => "Split H / V",
                        Some(_) => "Join H / V",
                        None => "Alt-Tab",
                    }),
                ]
            };
        // Advertise the actual control input in the icons: when a stick passes
        // through (felt in game) the editor is driven by the OTHER stick, or by
        // the D-pad when both pass through. Remap the left-stick glyphs to match.
        use crate::app::ControlInput;
        let (control, felt) = if editing {
            self.config_control_input()
        } else {
            (ControlInput::LeftStick, crate::app::PinFelt::default())
        };
        // The pin is felt on the RIGHT stick: that stick goes to the game to be felt
        // and the LEFT one becomes the pointer (`nav_drive_config_overlay`). The
        // D-pad is then what steps between dots; ADDING and DELETING stay on the
        // triggers, as they are everywhere - they act on the dot the pointer is on.
        let ls_cursor = editing && felt.rs && matches!(control, ControlInput::LeftStick);
        let mut hints = hints;
        if ls_cursor {
            for (pins, label) in hints.iter_mut() {
                match *label {
                    "Cursor" | "Move dot" => *pins = vec!["left_stick"],
                    "Pick dot" => *pins = vec!["dpad"],
                    _ => {}
                }
            }
        }
        if matches!(control, ControlInput::RightStick)
            && self.gamepad_nav.edit_level == crate::gamepad_nav::EditLevel::CurveDots
        {
            for (pins, label) in hints.iter_mut() {
                if *label == "Pick dot" {
                    *pins = vec!["dpad"];
                }
            }
            hints.insert(1, (vec!["right_stick"], "Cursor"));
        }
        let remap = move |pin: &'static str| -> &'static str {
            match control {
                ControlInput::LeftStick => pin,
                ControlInput::RightStick => match pin {
                    "left_stick" => "right_stick",
                    "left_stick_horizontal" => "right_stick_horizontal",
                    "left_stick_vertical" => "right_stick_vertical",
                    other => other,
                },
                ControlInput::Dpad => match pin {
                    "left_stick" | "left_stick_horizontal" | "left_stick_vertical" => "dpad",
                    other => other,
                },
            }
        };
        hints
            .into_iter()
            .map(|(pins, label)| {
                let glyphs = pins
                    .iter()
                    .map(|pin| {
                        let pin = remap(pin);
                        match self.gp_legend_glyph(ctx, skin, pin) {
                            Some(t) => ConfigGlyph::Tex(t),
                            None => ConfigGlyph::Token(gp_pin_token(pin).to_string()),
                        }
                    })
                    .collect();
                (glyphs, label.to_string())
            })
            .collect()
    }

    /// Bottom legend bar listing the active gamepad's button actions for the
    /// current nav context. Visible only while a nav-enabled gamepad drives the
    /// UI (`active_dev` set this frame by `run_gamepad_nav`).
    pub(crate) fn draw_gp_legend_bar(&self, ctx: &egui::Context) {
        let Some(dev) = self.gamepad_nav.active_dev.clone() else { return; };
        let skin = crate::canvas::remapper_icons::skin_from_device_id(&dev);
        let hints = self.gp_legend_hints();
        if hints.is_empty() { return; }

        egui::TopBottomPanel::bottom("gp_legend_bar")
            .resizable(false)
            .show_separator_line(true)
            .frame(egui::Frame::default()
                .fill(ctx.style().visuals.panel_fill)
                .inner_margin(egui::Margin::symmetric(12, 6)))
            .show(ctx, |ui| {
                // Manual measured flow so each hint (glyphs + shared label) wraps
                // onto the next row AS A UNIT. egui's `horizontal_wrapped` reflows
                // at the individual-widget level and would orphan a glyph from its
                // label; a nested `horizontal` doesn't wrap at all (it overflows +
                // crops). So we measure each hint group's width, greedily pack the
                // groups into rows, and render each row as its own horizontal line.
                // Inter-hint dividers are FIXED-height lines. Sizes are 1.2x base.
                const GLYPH: f32 = 21.6;
                const ITEM_PAD: f32 = 4.8; // around the "/" between multi-glyphs
                const LABEL_GAP: f32 = 2.4; // glyph → label
                const DIV_GAP: f32 = 5.0;   // around the inter-hint divider
                let div_stroke = egui::Stroke::new(1.0_f32, ui.visuals().weak_text_color());
                let label_font = crate::settings::ui_font(14.4);
                let slash_font = crate::settings::ui_font(13.2);
                let token_font = crate::settings::ui_font(14.4);
                let measure = |text: &str, font: &egui::FontId| -> f32 {
                    ui.painter()
                        .layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE)
                        .size().x
                };
                let slash_w = measure("/", &slash_font);

                // ── Build per-hint render specs + measured widths ──
                enum Elem { Tex(egui::TextureHandle), Token(String) }
                struct Spec { elems: Vec<Elem>, label: String, width: f32 }
                let mut specs: Vec<Spec> = Vec::with_capacity(hints.len());
                for (pins, label) in &hints {
                    let mut elems = Vec::new();
                    let mut w = 0.0f32;
                    for (j, pin) in pins.iter().enumerate() {
                        if j > 0 { w += 2.0 * ITEM_PAD + slash_w; }
                        if let Some(tex) = self.gp_legend_glyph(ctx, skin, pin) {
                            w += GLYPH;
                            elems.push(Elem::Tex(tex));
                        } else {
                            let tok = gp_pin_token(pin).to_string();
                            w += measure(&tok, &token_font);
                            elems.push(Elem::Token(tok));
                        }
                    }
                    w += LABEL_GAP + measure(label, &label_font);
                    specs.push(Spec { elems, label: label.to_string(), width: w });
                }

                // ── Greedily pack groups into rows ──
                let div_w = 2.0 * DIV_GAP + 1.0;
                let budget = (ui.available_width() - 4.0).max(1.0);
                let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
                let mut row_w = 0.0f32;
                for (i, s) in specs.iter().enumerate() {
                    let row_empty = rows.last().unwrap().is_empty();
                    let extra = if row_empty { s.width } else { div_w + s.width };
                    if !row_empty && row_w + extra > budget {
                        rows.push(vec![i]);
                        row_w = s.width;
                    } else {
                        rows.last_mut().unwrap().push(i);
                        row_w += extra;
                    }
                }

                // ── Render row by row ──
                ui.vertical(|ui| {
                    for row in &rows {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            for (k, &hi) in row.iter().enumerate() {
                                if k > 0 {
                                    ui.add_space(DIV_GAP);
                                    let (r, _) = ui.allocate_exact_size(
                                        egui::vec2(1.0, GLYPH), egui::Sense::hover());
                                    ui.painter().vline(
                                        r.center().x, r.top()..=r.bottom(), div_stroke);
                                    ui.add_space(DIV_GAP);
                                }
                                let s = &specs[hi];
                                for (j, elem) in s.elems.iter().enumerate() {
                                    if j > 0 {
                                        ui.add_space(ITEM_PAD);
                                        ui.label(egui::RichText::new("/").size(crate::settings::ui_size(13.2)).weak());
                                        ui.add_space(ITEM_PAD);
                                    }
                                    match elem {
                                        Elem::Tex(tex) => {
                                            ui.add(egui::Image::new(
                                                (tex.id(), egui::vec2(GLYPH, GLYPH))));
                                        }
                                        Elem::Token(tok) => {
                                            ui.label(egui::RichText::new(tok).strong().size(crate::settings::ui_size(14.4)));
                                        }
                                    }
                                }
                                ui.add_space(LABEL_GAP);
                                ui.label(egui::RichText::new(&s.label).size(crate::settings::ui_size(14.4)));
                            }
                        });
                    }
                });
            });
    }

    /// Cached glyph texture for a gamepad button pin under a skin (white-bg-free
    /// SVG rendered with native colors). Cached per (skin, pin) on ctx temp data.
    pub(crate) fn gp_legend_glyph(&self, ctx: &egui::Context,
        skin: crate::canvas::remapper_icons::Skin, pin: &str)
        -> Option<egui::TextureHandle>
    {
        let key = egui::Id::new(("gp_legend_glyph", skin.as_str(), pin));
        if let Some(t) = crate::widgets::tex_cache::get(&ctx, key) {
            return Some(t);
        }
        let bytes = crate::canvas::remapper_icons::pin_svg(skin, pin)?;
        let svg = std::str::from_utf8(bytes).ok()?;
        // Native colors (transparent tint → recolor pass skipped).
        let img = crate::canvas::viewer::rasterize_svg_recolored(
            svg, 36, 36, "override", egui::Color32::TRANSPARENT)?;
        let t = ctx.load_texture(format!("gp_legend_{}_{}", skin.as_str(), pin),
            img, egui::TextureOptions::LINEAR);
        crate::widgets::tex_cache::put(&ctx, key, t.clone());
        Some(t)
    }
}
