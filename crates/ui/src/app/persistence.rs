//! Workspace persistence: snapshotting tab state, the opt-in workspace
//! save, and the always-on crash-recovery autosave. Also the overlay
//! accessors the viewport host reads each frame.

use super::*;

impl FlexInputApp {

    /// Snapshot the full tab/canvas state into a `PersistedWorkspace`. Shared
    /// by the opt-in workspace save and the always-on crash-recovery save so
    /// both serialize identical state.
    pub(crate) fn build_persisted_workspace(&self) -> PersistedWorkspace {
        let tabs: Vec<PersistedTab> = self.tabs.iter().map(|t| {
            // Attribute sub-patch-sourced overlay pins into their sub-patches so
            // they travel with a preset. Operate on the serialize-time clones —
            // never the live snarl/overlays.
            // The patch's own settings, a layer being edited or not.
            let mut snarl = crate::canvas::sanitize_snarl_for_save(&t.canvas.base_snarl());
            let mut overlay = t.overlay.clone();
            let mut config = t.config.clone();
            crate::canvas::node::attribute_overlays_into_subpatches(
                &mut snarl, &mut overlay, &mut config);
            PersistedTab {
                title: t.title.clone(),
                file_path: t.file_path.clone(),
                bound_exes: t.bound_exes.clone(),
                auto_bypass: t.auto_bypass,
                snarl,
                easy_preset_path: t.easy_state.primary_link(&t.canvas.snarl),
                easy_presets: t.easy_state.saved_links(),
                easy_shown: t.easy_state.shown,
                view_salt: t.view_salt,
                overlay,
                config,
                device_memory: t.canvas.device_memory.clone(),
                layers: t.canvas.saved_layers(),
            }
        }).collect();
        PersistedWorkspace {
            version: 1,
            active_tab: self.active_tab,
            tabs,
        }
    }

    /// Field-split accessor for the overlay viewport (`crate::overlay`):
    /// the active tab (mutably — its snarl renders the pinned elements and
    /// its `overlay` layout gets edited), the live signal map, and a clone
    /// of the panic shortcut. One method so the borrows stay disjoint.
    pub(crate) fn overlay_parts(&mut self) -> (
        &mut PatchTab,
        &HashMap<(String, String), Signal>,
        PanicShortcut,
    ) {
        let shortcut = self.panic_shortcut.clone();
        let idx = self.active_tab.min(self.tabs.len().saturating_sub(1));
        (&mut self.tabs[idx], &self.last_signals, shortcut)
    }

    /// The active tab's index, clamped to the tabs that exist - the same idx
    /// [`Self::overlay_parts`] resolves, readable without the snarl borrow.
    pub(crate) fn overlay_tab_idx(&self) -> usize {
        self.active_tab.min(self.tabs.len().saturating_sub(1))
    }

    /// The snapshot the processing thread is running RIGHT NOW - the active tab's
    /// graph as published last frame. Read-only by nature (an `ArcSwap` load), so
    /// anything that wants the live topology takes this instead of rebuilding the
    /// graph from the snarl and paying for a whole second build (see
    /// [`crate::mapping_routes`], which reads it).
    pub(crate) fn live_graph(&self) -> std::sync::Arc<flexinput_engine::ProcessingGraph> {
        self.proc_graph.load_full()
    }

    /// The physical pads connected RIGHT NOW, in the order the device pool lists
    /// them. The mappings preview needs this rather than the patch's own source
    /// nodes: a pad configured long ago and left on the canvas is in the graph but
    /// not in hand, and drawing IT shows a model that answers to nothing being
    /// pressed.
    pub(crate) fn connected_pads(&self) -> Vec<String> {
        self.devices
            .iter()
            .map(|d| d.id.clone())
            .filter(|id| crate::app::graph::is_physical_pad_id(id))
            .collect()
    }

    /// The connected pads as `(id, display name)`, for the mappings preview's
    /// pad picker. Names come from the device pool, so an unnamed adapter reads
    /// as its SDL/gilrs name rather than a bare id.
    pub(crate) fn connected_pad_names(&self) -> Vec<(String, String)> {
        self.devices
            .iter()
            .filter(|d| crate::app::graph::is_physical_pad_id(&d.id))
            .map(|d| (d.id.clone(), d.display_name.clone()))
            .collect()
    }

    /// Mirror a menu's `menu_rect` into any OPEN sub-patch editor that owns the
    /// menu's node, so the editor's full-snarl write-back (`show_subpatch_editors`)
    /// doesn't clobber a placement the menu overlay wrote to the embedded copy.
    /// `outer` is the first-level sub-patch node the menu lives in (`None` = the
    /// menu sits on the tab canvas, where no editor clone exists to reconcile);
    /// `inner` is the menu's NodeId, identical in the editor's clone (its slots
    /// were seeded aligned).
    pub(crate) fn write_menu_rect_to_editors(
        &mut self, outer: Option<NodeId>, inner: NodeId, key: &str, r: [f32; 4],
    ) {
        let Some(outer) = outer else { return; };
        let val = serde_json::json!([r[0], r[1], r[2], r[3]]);
        let active = self.active_tab;
        for ed in self.sub_patch_editors.iter_mut() {
            if ed.tab_idx == active
                && ed.parent_editor_idx.is_none()
                && ed.node_id == outer
            {
                if let Some(node) = ed.canvas.snarl.get_node_mut(inner) {
                    node.params.insert(key.to_string(), val.clone());
                }
            }
        }
    }

    /// The gamepad-focused config tweak-pin index (M3.5), for the config
    /// overlay to light up + pass through. `None` = no gamepad focus.
    pub(crate) fn config_nav_focus(&self) -> Option<usize> {
        self.gamepad_nav.config_index
    }

    /// Whether the gamepad is editing the focused config pin (M3.6) and whether
    /// a nav-enabled gamepad is currently driving — for the overlay's legend to
    /// show the right hints (and only while a pad is active).
    pub(crate) fn config_nav_state(&self) -> (bool, bool) {
        let editing = self.gamepad_nav.edit_level != crate::gamepad_nav::EditLevel::Widget
            && self.gamepad_nav.config_nav_sel.is_some();
        (editing, self.gamepad_nav.active_dev.is_some())
    }

    /// The right-stick virtual cursor position + visibility (M3.6), for the
    /// config overlay to draw it in its own viewport.
    pub(crate) fn config_cursor(&self) -> (egui::Pos2, bool) {
        (self.gamepad_nav.cursor_pos, self.gamepad_nav.cursor_visible)
    }

    /// Config overlay pass-through policy (top-bar checkbox). `false` (default) =
    /// input passes only while a pin is being tweaked; `true` = focused pin always
    /// passes.
    pub(crate) fn config_passthrough_default(&self) -> bool {
        self.settings.config_overlay_passthrough_default
    }

    /// Persist the pass-through policy from the overlay's top-bar checkbox.
    pub(crate) fn set_config_passthrough_default(&mut self, v: bool) {
        self.settings.config_overlay_passthrough_default = v;
        self.settings_dirty = true;
    }

    // config_nav_active_dev / config_curve_sel / config_curve_bias were removed:
    // the pinned bodies now gate `gp_nav_active` / `gp_nav_curve_sel` /
    // `gp_nav_curve_bias` against `crate::widgets::nav_pass` (the root nav pass,
    // readable from any viewport), so the overlay no longer republishes them.

    /// When the focused config pin is a mapping module (Remapper / Map Action)
    /// AND the user is editing a mapping card's response curve, the entered
    /// card's index — so the overlay passes THAT card's input through (and
    /// nothing else). `None` otherwise (a mapping pin blocks everything).
    pub(crate) fn config_remapper_card_edit(&self) -> Option<usize> {
        use crate::gamepad_nav::EditLevel;
        let (outer, _, _) = self.gamepad_nav.config_nav_sel.as_ref()?;
        if !matches!(
            self.gamepad_nav.edit_level,
            EditLevel::CurveDots | EditLevel::CurveDot
        ) {
            return None;
        }
        let mid = self.nav_selected_module_id(*outer)?;
        matches!(mid.as_str(), "module.remapper" | "module.map_action")
            .then_some(self.gamepad_nav.remap_card)
    }

    /// The JSM setting the pad is currently on, if the config overlay's selection
    /// is a JSM pin — the editor (whose focused field says which) or one fader.
    ///
    /// Drives the tuning passthrough: which of the pad's inputs reaches the game
    /// depends on which SETTING is in hand, not on the module.
    pub(crate) fn config_jsm_focus(&self) -> Option<String> {
        let (outer, _, elem) = self.gamepad_nav.config_nav_sel.as_ref()?;
        if self.nav_selected_module_id(*outer)? != "module.jsm" {
            return None;
        }
        if let Some(name) = crate::canvas::viewer::jsm_knob_name_of(elem) {
            return Some(name.to_string());
        }
        if elem != "editor" {
            return None;
        }
        // Field 0 is the Calibrate RWC row (see `nav_fields_for`), so the faders
        // start at field 1.
        self.nav_jsm_knobs(*outer)
            .get(self.gamepad_nav.field_index.checked_sub(1)?)
            .map(|k| k.name.clone())
    }

    /// The overlay's live repaint rate (clamped to the settings bounds).
    pub(crate) fn overlay_fps(&self) -> u32 {
        self.settings.overlay_fps
            .clamp(settings::OVERLAY_FPS_MIN, settings::OVERLAY_FPS_MAX)
    }

    /// The info overlay's own window, while it shows in one instead of over the screen
    /// (Settings → Pin & overlays): its background, and where it was last.
    pub(crate) fn overlay_window(&self) -> Option<crate::overlay::OverlayWindow> {
        let [r, g, b] = self.settings.overlay_window_bg;
        self.settings.overlay_in_window.then(|| crate::overlay::OverlayWindow {
            bg: egui::Color32::from_rgb(r, g, b),
            transparent: self.settings.overlay_window_transparent,
            rect: self.settings.overlay_window_rect,
        })
    }

    /// Keep where the overlay window is (`[x, y, w, h]`, 100% points), for it to open
    /// there again.
    pub(crate) fn keep_overlay_window_rect(&mut self, rect: [f32; 4]) {
        let moved = self.settings.overlay_window_rect
            .is_none_or(|was| was.iter().zip(rect).any(|(a, b)| (a - b).abs() > 1.0));
        if moved {
            self.settings.overlay_window_rect = Some(rect);
            self.settings_dirty = true;
        }
    }

    /// Serialize the current tab set to workspace.json. No-op if the user
    /// has not opted in to workspace persistence.
    pub(crate) fn save_workspace_now(&self) {
        if !self.settings.keep_workspace { return; }
        settings::save_workspace(&self.build_persisted_workspace());
    }

    /// Sum `mutation_gen` over all tabs. Used as the cheap dirty signal for the
    /// crash-recovery autosave — it advances on every snarl mutation (any
    /// push_undo / push_snapshot / undo / redo), so a change between frames
    /// means persistent state changed.
    pub(crate) fn total_mutation_gen(&self) -> u64 {
        self.tabs.iter().map(|t| t.canvas.mutation_gen).fold(0u64, u64::wrapping_add)
    }

    /// Write the crash-recovery snapshot if (and only if) a settled edit
    /// happened since the last write. Called once per frame from `update`.
    /// Independent of `keep_workspace`: even a user who never opted into tab
    /// persistence must not lose work to a GPU-loss relaunch. The write is
    /// atomic (temp + rename) so the panic-hook / relaunch path can never read
    /// a half-written file.
    pub(crate) fn maybe_write_recovery_snapshot(&mut self) {
        let gen = self.total_mutation_gen();
        if gen == self.last_recovery_mutation_gen {
            return;
        }
        self.last_recovery_mutation_gen = gen;
        settings::save_recovery(&self.build_persisted_workspace());
    }
}
