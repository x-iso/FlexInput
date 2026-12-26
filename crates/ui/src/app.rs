use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use eframe::egui;
use egui_snarl::{InPinId, NodeId, OutPinId, Snarl};
use flexinput_core::{ModuleDescriptor, PinDescriptor, Signal, SignalType, SubPatchPin};
use flexinput_devices::{init_backends, DeviceBackend, HidHideClient, MidiBackend, PhysicalDevice};
use flexinput_engine::{
    current_sample_rate, spawn_processing_thread, Engine, NodeSnap, ProcessingGraph,
    ProcessingOutput, SinkBus,
};
use flexinput_modules::all_modules;
use flexinput_virtual::VirtualDevice;

use crate::{
    canvas::node::{ExposedModule, UiSubPatch},
    canvas::ClipboardData,
    canvas::{Canvas, NodeData},
    guide_watcher::{
        spawn_chord_watcher, ChordWatchConfig, NavClaims, ShortcutSpec, ShortcutToggles,
    },
    panels::{
        physical_devices,
        virtual_devices::{SharedDevicePool, VirtualDevicePanel},
    },
    panic_hotkey::{load_panic_shortcut, save_panic_shortcut, spawn_panic_hotkey_listener},
    pin_hotkey::spawn_pin_hotkey_listener,
    settings::{self, AppSettings, PersistedTab, PersistedWorkspace, PinShortcut},
};

// ── Split-out modules ─────────────────────────────────────────────────────────
//
// `app.rs` is a facade: it keeps `FlexInputApp` and its companion structs, the
// `eframe::App` impl, and re-exports everything moved into `app/` so that every
// pre-split path (`crate::app::X`) still resolves — no consumer edits.
//
// Children carry `use super::*;`, so they see these imports and the app's own
// private items exactly as they did when they lived here.
mod bind_window;
mod bluetooth_window;
mod chrome;
mod config_route;
mod devices_pool;
pub(crate) mod fonts; // the canvas tests' picture rig draws with the app's fonts
pub(crate) mod graph;
mod hidhide_ui;
mod jsm_ports;
mod main_window;
mod nav;
mod persistence;
mod settings_window;
mod subpatch;
mod threads;

pub(crate) use chrome::*;
pub(crate) use config_route::*;
/// The pinned elements' field table, for a Style 2 pin to draw them from (`pin_style2`),
/// and for a layer to read a param's default off (`layers::param_default`).
pub(crate) use nav::{element_fields, field_hint, NAV_FIELD_ELEMENTS};
// Re-exported at crate level by lib.rs, so it needs to stay `pub` here — the
// glob above would otherwise narrow it to pub(crate).
pub use chrome::render_app_icon;
pub(crate) use devices_pool::*;
use fonts::setup_fonts;
pub(crate) use graph::*;
use main_window::{
    paint_window_veil, window_facts, UiPassAcc, WindowFreeze, WindowStep, WAKE_PASSES,
};
pub(crate) use nav::draw_config_field_glow;
pub(crate) use nav::draw_remap_card_glow;
#[cfg(test)]
pub(crate) use nav::request_card_glow;
pub(crate) use nav::{
    draw_requested_card_glow, draw_requested_field_hud, nav_card_focus_rect, nav_field_focus_rect,
};
pub(crate) use nav::{
    draw_canvas_jump_glow, draw_easy_jump_glow, draw_io_panel_jump_glow, jump_glow_active,
    jump_glow_body_rect, jump_glow_wants, jump_glow_wants_curve, io_jump_host,
    request_jump_glow, JumpGlow,
};
pub(crate) use subpatch::*;
pub(crate) use threads::*;

/// A chip click's walk to the editor where the mapping lives: one step per
/// frame, each sub-patch editor opening the frame after it is asked for.
#[derive(Clone)]
pub(crate) struct JumpNav {
    /// The tab the walk belongs to (made active on the first step).
    pub tab: usize,
    /// The chain of node ids - the tab's canvas down to the module.
    pub path: Vec<usize>,
    /// How far down the chain the walk has reached.
    pub stage: usize,
    /// The card list the glow rings in (its scope).
    pub scope: &'static str,
    /// The card the glow rings (its id).
    pub cid: Option<String>,
    /// The destination pin of a digital-triggers bridge section - a source-
    /// level setting no card list spells, which in Easy mode lands on the
    /// device's row in the I/O panel. `None` for every other section.
    pub dest: Option<String>,
    /// A curve click: the ring belongs on the card's response-curve section
    /// (or, for a wire curve, the module's node) rather than the card.
    pub curve: bool,
    /// Whether the walk borrowed Advanced mode from an Easy layout, to hand
    /// it back when it lands in a window of its own.
    pub from_easy: bool,
    /// When the walk began - its stall deadline.
    pub began: std::time::Instant,
}

/// Build a `ShortcutSpec` from a target's saved combo/mode/gap, or `None` if
/// the combo is unassigned/empty.
fn shortcut_spec_from(
    combo: &Option<Vec<String>>,
    mode: &str,
    gap_ms: f32,
) -> Option<ShortcutSpec> {
    combo
        .as_ref()
        .filter(|c| !c.is_empty())
        .map(|c| ShortcutSpec {
            combo: c.clone(),
            mode: mode.to_string(),
            gap_ms,
        })
}

/// Resolve the shortcut chords for the background watcher. All five are always
/// handed over; `nav_only` tells the watcher to restrict the four window
/// shortcuts to the nav-selected pads (the config-overlay chord is always
/// unconditional).
fn chord_watch_config_from(s: &AppSettings) -> ChordWatchConfig {
    ChordWatchConfig {
        nav_only: s.gamepad_chords_nav_only,
        home_exclusive: s.gamepad_home_exclusive,
        seethrough: shortcut_spec_from(
            &s.seethrough_chord,
            &s.seethrough_chord_mode,
            s.seethrough_chord_gap_ms,
        ),
        panic: shortcut_spec_from(&s.panic_chord, &s.panic_chord_mode, s.panic_chord_gap_ms),
        overlay: shortcut_spec_from(
            &s.overlay_chord,
            &s.overlay_chord_mode,
            s.overlay_chord_gap_ms,
        ),
        pin: shortcut_spec_from(&s.pin_chord, &s.pin_chord_mode, s.pin_chord_gap_ms),
        config: shortcut_spec_from(
            &s.config_overlay_chord,
            &s.config_overlay_chord_mode,
            s.config_overlay_chord_gap_ms,
        ),
        phase: shortcut_spec_from(
            &s.phase_overlay_chord,
            &s.phase_overlay_chord_mode,
            s.phase_overlay_chord_gap_ms,
        ),
        mappings: shortcut_spec_from(
            &s.mappings_overlay_chord,
            &s.mappings_overlay_chord_mode,
            s.mappings_overlay_chord_gap_ms,
        ),
        tab_prev: shortcut_spec_from(
            &s.tab_prev_chord,
            &s.tab_prev_chord_mode,
            s.tab_prev_chord_gap_ms,
        ),
        tab_next: shortcut_spec_from(
            &s.tab_next_chord,
            &s.tab_next_chord_mode,
            s.tab_next_chord_gap_ms,
        ),
        patch_chords: Vec::new(),
    }
}

/// The active patch's mapping cards whose chord has Home or Capture in it with
/// something else (sorted, each once), its layers' cards among them: the shortcut
/// watcher lets such a chord through to the patch rather than withholding Home for
/// a shortcut (`guide_watcher::patch_chords_held`).
pub(crate) fn patch_leader_chords(canvas: &Canvas) -> Vec<Vec<String>> {
    const LEADERS: [&str; 2] = ["btn_guide", "btn_capture"];
    fn cards(mappings: Option<&serde_json::Value>, out: &mut Vec<Vec<String>>) {
        for card in mappings.and_then(|v| v.as_array()).into_iter().flatten() {
            let mut chord: Vec<String> = card
                .get("in")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if chord.len() < 2 || !chord.iter().any(|p| LEADERS.contains(&p.as_str())) {
                continue;
            }
            chord.sort();
            chord.dedup();
            if !out.contains(&chord) {
                out.push(chord);
            }
        }
    }
    fn walk(snarl: &Snarl<NodeData>, out: &mut Vec<Vec<String>>) {
        for (_, n) in snarl.nodes_ids_data() {
            if matches!(
                n.value.module_id.as_str(),
                "module.remapper" | "module.map_action"
            ) {
                cards(n.value.params.get("mappings"), out);
            }
            if let Some(sp) = n.value.subpatch.as_ref() {
                walk(&sp.snarl, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&canvas.snarl, &mut out);
    for (_, _, _, layer) in crate::layers::all_layers(&canvas.layers, &canvas.snarl) {
        for s in layer.settings.iter().filter(|s| s.key == "mappings") {
            cards(Some(&s.value), &mut out);
        }
    }
    out.sort();
    out
}

/// When set, internal `request_repaint_throttled()` callers (scope
/// renderers, animation widgets, etc.) skip their repaint request,
/// letting the explicit base-rate scheduler at the end of `update()`
/// dictate the next frame. This is the ONLY way to actually enforce a
/// repaint ceiling in egui — `request_repaint_after(d)` is a "no later
/// than d" hint that any `request_repaint()` (delay 0) call will beat
/// in the same frame. Without suppressing those at source, the 5 Hz
/// background throttle and the user's 15/30/60 Hz Repaint rate setting
/// have no effect on heavy scope-laden patches.
///
/// Set at the very top of `App::update()` based on viewport focus state
/// and the current Repaint rate setting; consumed by every renderer
/// that would otherwise call `request_repaint()` unconditionally.
pub(crate) static REPAINT_SUPPRESSED: AtomicBool = AtomicBool::new(false);

/// Renderer-internal repaint request that honors `REPAINT_SUPPRESSED`.
/// Replaces bare `ctx.request_repaint()` in widget code so the
/// throttle / background-cap can actually take effect.
pub(crate) fn request_repaint_throttled(ctx: &egui::Context) {
    if !REPAINT_SUPPRESSED.load(Ordering::Relaxed) {
        ctx.request_repaint();
    }
}

/// Human-readable name for a chord button signal (e.g. `"btn_lb"` →
/// `"LB"`). Falls back to the raw signal name for anything we don't
/// recognise.
fn pretty_chord_name(sig: &str) -> String {
    match sig {
        "btn_south" => "South / A".to_string(),
        "btn_east" => "East / B".to_string(),
        "btn_west" => "West / X".to_string(),
        "btn_north" => "North / Y".to_string(),
        "btn_lb" => "LB / L1".to_string(),
        "btn_rb" => "RB / R1".to_string(),
        "btn_lt_dig" => "LT (digital)".to_string(),
        "btn_rt_dig" => "RT (digital)".to_string(),
        "btn_ls" => "L-Stick click".to_string(),
        "btn_rs" => "R-Stick click".to_string(),
        "btn_start" => "Start / Options".to_string(),
        "btn_back" => "Back / Share / Create".to_string(),
        "btn_touchpad" => "Touchpad click".to_string(),
        "btn_mute" => "Mute".to_string(),
        other => other.to_string(),
    }
}

/// Human label for a gamepad button COMBO (`["btn_lb","btn_rb"]` → "LB / L1 +
/// RB / R1"). Empty/None handled by callers.
fn pretty_chord_combo(combo: &[String]) -> String {
    combo
        .iter()
        .map(|p| pretty_chord_name(p))
        .collect::<Vec<_>>()
        .join(" + ")
}

pub struct PatchTab {
    pub title: String,
    pub file_path: Option<std::path::PathBuf>,
    /// Exe filenames that auto-switch to this tab (e.g. `["game.exe", "launcher.exe"]`).
    pub bound_exes: Vec<String>,
    pub canvas: Canvas,
    /// Stateless panel renderer. Devices themselves live in the app-level
    /// `shared_virtual_devices` pool, not on the tab.
    pub virtual_panel: VirtualDevicePanel,
    /// Manual bypass: stop sending output from this tab's virtual/physical sinks.
    pub bypassed: bool,
    /// Auto-bypass: suppress output whenever no bound process is in the foreground.
    pub auto_bypass: bool,
    /// Ephemeral Easy-mode UI state for this tab. Recomputed from the
    /// canvas on activation, not serialized to `.fxp`.
    pub easy_state: EasyState,
    /// Stable salt keying this tab's canvas pan/zoom, kept in sync with
    /// `canvas.view_salt`. Persisted via `PersistedTab.view_salt` so each tab
    /// keeps its own independent view across tab switches and restarts.
    pub view_salt: u64,
    /// Screen-overlay layout (pinned module elements + decorations on the
    /// transparent info overlay). Persisted with the tab (workspace + .fxp).
    pub overlay: crate::canvas::OverlayLayout,
    /// Config-overlay layout (curated, editable tweak-pins on the transparent
    /// config overlay — M3). Same `OverlayLayout` shape as `overlay`, but its
    /// pins are the module's INTERACTIVE elements (sliders/curves/toggles),
    /// tweaked live over a game. Persisted with the tab (workspace + .fxp).
    pub config: crate::canvas::OverlayLayout,
}

/// Per-tab transient state used only when Easy mode is active. Holds the
/// preset-switch confirmation flow and a cached "current preset identity"
/// so we can detect when the in-canvas sub-patch has been tweaked away
/// from the on-disk preset. None of this is persisted.
#[derive(Default)]
pub struct EasyState {
    /// Pending preset-switch confirmation. When set, the center panel
    /// shows a "discard your tweaks?" modal; on confirm the preset at
    /// this path is applied.
    pub pending_preset_switch: Option<std::path::PathBuf>,
    /// Per Easy-mode sub-patch (by outer node id): path + canonical-JSON content
    /// hash of the preset last loaded into it. Set when the user picks a chip;
    /// compared against the live sub-patch hash each frame to detect dirty
    /// state. A hash of 0 means "just restored from disk, not checked yet".
    pub loaded_preset: HashMap<usize, (std::path::PathBuf, u64)>,
    /// The outer node id of the sub-patch Easy mode shows (its tab row's pick).
    /// `None`, or one no longer in Easy mode: the primary (`easy::subpatches`).
    pub shown: Option<usize>,
    /// Transient: set by a preset / sub-patch load to the outer sub-patch node
    /// id whose stored overlay/config pins should be re-materialized onto the
    /// tab's info + config overlays. Consumed once by `center_panel::show`.
    pub overlay_reload_node: Option<usize>,
    /// When the preset bar last worked out "modified", for what (canvas
    /// generation, sub-patch, its link's hash), and the answer.
    pub dirty_cache: Option<(std::time::Instant, (u64, Option<usize>, Option<u64>), bool)>,
}

impl EasyState {
    /// What a saved tab or patch kept: each sub-patch's preset path (`links`),
    /// and the single path older saves kept (`legacy`), which was the primary's.
    /// Hashes start at 0, to be confirmed against the live sub-patch.
    pub(crate) fn restored(
        snarl: &egui_snarl::Snarl<NodeData>,
        legacy: Option<std::path::PathBuf>,
        links: std::collections::BTreeMap<usize, std::path::PathBuf>,
        shown: Option<usize>,
    ) -> Self {
        let mut loaded_preset: HashMap<usize, (std::path::PathBuf, u64)> =
            links.into_iter().map(|(id, p)| (id, (p, 0))).collect();
        if let (Some(p), Some(primary)) = (legacy, crate::easy::subpatches::primary(snarl)) {
            loaded_preset.entry(primary.0).or_insert((p, 0));
        }
        Self {
            loaded_preset,
            shown,
            ..Default::default()
        }
    }

    /// The preset link of sub-patch `id`.
    pub(crate) fn link(
        &self,
        id: Option<egui_snarl::NodeId>,
    ) -> Option<&(std::path::PathBuf, u64)> {
        self.loaded_preset.get(&id?.0)
    }

    /// Every sub-patch's preset path, to save.
    pub(crate) fn saved_links(&self) -> std::collections::BTreeMap<usize, std::path::PathBuf> {
        self.loaded_preset
            .iter()
            .map(|(id, (p, _))| (*id, p.clone()))
            .collect()
    }

    /// The primary's preset path, for the field older builds read.
    pub(crate) fn primary_link(
        &self,
        snarl: &egui_snarl::Snarl<NodeData>,
    ) -> Option<std::path::PathBuf> {
        self.link(crate::easy::subpatches::primary(snarl))
            .map(|(p, _)| p.clone())
    }
}

impl PatchTab {
    pub(crate) fn new_untitled(n: u32) -> Self {
        let view_salt = crate::canvas::next_canvas_salt();
        let mut canvas = Canvas::new();
        canvas.set_view_salt(view_salt);
        Self {
            title: if n == 1 {
                "Untitled".to_string()
            } else {
                format!("Untitled {}", n)
            },
            file_path: None,
            bound_exes: vec![],
            canvas,
            virtual_panel: VirtualDevicePanel::new(),
            bypassed: false,
            auto_bypass: false,
            easy_state: EasyState::default(),
            view_salt,
            overlay: Default::default(),
            config: Default::default(),
        }
    }
}

/// Predicate: does this canvas look like an Easy-mode-compatible
/// patch? Used by File→Load Patch to auto-flip to Easy mode when a
/// `.fxsp` is opened. Requires exactly one `subpatch` node whose
/// inner UiSubPatch:
///   * has at least one AutoMap-typed inlet AND one AutoMap-typed
///     outlet (so wiring.rs::rewire can connect a device.source and
///     virtual sinks through it), and
///   * has a non-empty layout (`items` Vec) so the central panel
///     shows actual content rather than "(pick a preset to begin)".
/// Allows any number of device.source / device.sink nodes (zero in
/// the .fxsp case since we just loaded a bare sub-patch).
fn is_easy_compatible_canvas(canvas: &crate::canvas::Canvas) -> bool {
    use flexinput_core::SignalType;
    let mut subpatch_node: Option<&NodeData> = None;
    for (_, n) in canvas.snarl.nodes_ids_data() {
        match n.value.module_id.as_str() {
            "subpatch" => {
                if subpatch_node.is_some() {
                    return false;
                } // more than one
                subpatch_node = Some(&n.value);
            }
            "device.source" | "device.sink" => {} // allowed
            _ => return false,                    // foreign node
        }
    }
    let Some(node) = subpatch_node else {
        return false;
    };
    let Some(sp) = node.subpatch.as_ref() else {
        return false;
    };
    let has_in = sp
        .pins_in
        .iter()
        .any(|p| p.signal_type == SignalType::AutoMap);
    let has_out = sp
        .pins_out
        .iter()
        .any(|p| p.signal_type == SignalType::AutoMap);
    has_in && has_out && !sp.items.is_empty()
}

// ── Sub-patch editor windows ──────────────────────────────────────────────────

struct SubPatchEditor {
    tab_idx: usize,
    /// NodeId of the sub-patch node in the *parent* snarl (tab canvas or a parent editor).
    node_id: NodeId,
    /// Index into sub_patch_editors of the parent editor, or None if parented to the tab canvas.
    parent_editor_idx: Option<usize>,
    canvas: Canvas,
    open: bool,
    /// Last canvas.clipboard_gen seen; used to detect a genuine user copy inside this editor.
    last_clipboard_gen: u64,
    /// Last mutation_gen of the parent canvas that this editor synced its
    /// inner snarl from. Used to skip the per-frame `*sp.snarl.clone()`
    /// pre-sync when the parent hasn't mutated. `None` means "never synced"
    /// (force a sync on the next frame).
    last_synced_parent_gen: Option<u64>,
    /// Inner canvas mutation_gen at end of the previous frame. If unchanged
    /// at end of current frame, the user did not edit anything inside this
    /// editor, so the write-back snarl clone (line ~11205) can be skipped
    /// entirely — saving a full 50-node graph clone per idle editor frame.
    last_inner_gen: Option<u64>,
    freeze: WindowFreeze,
}

pub struct FlexInputApp {
    engine: Engine,
    tabs: Vec<PatchTab>,
    active_tab: usize,
    next_untitled: u32,
    descriptors: Vec<ModuleDescriptor>,
    /// MIDI backend shared with the I/O thread (UI uses it for CC learning).
    midi_backend: Arc<Mutex<Option<MidiBackend>>>,
    /// Physical device list refreshed by the I/O thread; UI reads for display.
    devices: Vec<PhysicalDevice>,
    shared_devices: Arc<RwLock<Vec<PhysicalDevice>>>,
    /// Latest raw device signals (written by I/O thread at the polling rate); used for canvas display.
    last_signals: HashMap<(String, String), Signal>,
    /// Each pad's calibration this frame (`calibration::pad_calibration`), for what reads the
    /// raw `last_signals` of a pad rather than a patch's: gamepad navigation, its cursor, the
    /// phase tuner.
    pad_cals: HashMap<String, flexinput_engine::eval::PadCalibration>,
    /// Pad ids whose warm-up state has been handled since they connected —
    /// measured, skipped, or with nothing to measure (no capture) — so each
    /// gets one connect-time prompt, and a pad that reconnects gets a fresh
    /// one (`warmup_overlay`).
    warmup_handled: HashSet<String>,
    /// When each connected pad was first seen streaming a gyro, so its connect-time
    /// measurement starts only once the pad has settled. A pad that appears, vanishes
    /// and re-appears must not have its measurement begun in the gap.
    warmup_seen: HashMap<String, std::time::Instant>,
    /// A Steam Controller being taken over right now: the HidHide apply is cycling its
    /// device nodes, which drops the pad out of enumeration for a moment so a program
    /// that already had it open lets go. The connect-time gyro measurement waits for
    /// that, and the warm-up overlay draws the wait as the prompt's first stage. Set
    /// once per pad per FlexInput session — `server::cycled_record` is what makes it
    /// once (`settings_window::note_takeover`, `takeover_stage`).
    takeover: Option<settings_window::TakeoverWatch>,
    /// Per-frame snapshot of [`Self::sink_bus`] — what the engine actually
    /// routed to each `(device_id, sink pin)` on the last tick, direct wires and
    /// Auto-Map alike. The canvas reads it to tell a device inlet the bus drives
    /// apart from one nothing drives, and to glow the former (an auto-mapped
    /// inlet has no wire to walk upstream, so it is the only value available).
    last_sink_bus: HashMap<(String, String), Signal>,
    eval_cache: HashMap<(NodeId, usize), Option<Signal>>,
    logo_texture: Option<egui::TextureHandle>,
    /// Transient HidHide control handle — opened only while the legacy HidHide
    /// window is in use, then released. Never held persistently (that blocks the
    /// elevated helper from opening the exclusive control device).
    hidhide: Option<HidHideClient>,
    /// Whether the HidHide driver is installed (detected once at startup without
    /// holding the handle). Gates the "Hide originals" toggle. On Linux: whether
    /// the hide helper can start (pkexec is there).
    hidhide_installed: bool,
    /// The Linux hide helper, started on the first controller to hide.
    #[cfg(target_os = "linux")]
    linux_hide: flexinput_devices::linux_hide::HideClient,
    /// Debounce for HidHide reconcile: the (active, sorted vid/pid targets, each
    /// with its keep-after-exit flag) last sent to the helper, so we don't
    /// re-apply identical state.
    hidhide_last_active: Option<bool>,
    hidhide_last_targets: Vec<(u16, u16, bool)>,
    /// Physical device ids the patch remaps to a virtual output, as of the last
    /// reconcile walk — the devices "Hide original controllers" hides when
    /// nothing manual overrides them. Empty while that setting is off.
    hidhide_auto_ids: HashSet<String>,
    /// The keep-after-exit instance ids of the last SUCCESSFUL apply, handed back
    /// by its worker thread; the UI thread copies them into settings.
    hidhide_kept_report: std::sync::Arc<std::sync::Mutex<Option<Vec<String>>>>,
    /// What the last apply cycled in software, and what it could not put back, as
    /// handed back by that worker thread. The UI turns these into the notice asking
    /// for a physical replug — only the UI can tell whether the pad came back where it
    /// is actually read.
    hidhide_replug_report: std::sync::Arc<std::sync::Mutex<Option<settings_window::ReplugReport>>>,
    /// When an apply last cycled device nodes, and which node ids: if the pad behind
    /// one of them is still missing from enumeration a few seconds later, the software
    /// replug did not do it, however the helper's own check read.
    hidhide_cycled: Option<(std::time::Instant, Vec<String>)>,
    /// Short-lived lines for the notice overlay: the text and when it was queued.
    notices: Vec<(String, std::time::Instant)>,
    /// App start, for the startup grace before releasing pads a previous
    /// session kept hidden (devices may not be enumerated yet).
    hidhide_started: std::time::Instant,
    /// Force a HidHide reconcile next frame (set by the toggle and at startup).
    hidhide_dirty: bool,
    /// Order-independent hash of the connected device-id set; the reconcile's
    /// snarl walk only runs when this changes (plug/unplug), the dirty flag is set,
    /// or the slow fallback interval elapses — never every frame.
    hidhide_last_device_sig: u64,
    /// Last time the reconcile walk ran (throttle for patch-wiring edits).
    hidhide_last_reconcile: std::time::Instant,
    /// Session cache of `physical device id → (vid, pid)`, refreshed from the
    /// live device list on every reconcile. Read by the two paths that keep a
    /// mask over a gap in enumeration: `hidhide_sticky`, which keeps it for as
    /// long as the patch still wires the pad up, and the blip grace below, which
    /// keeps it for a few seconds. A pad that's still wired in the patch thus
    /// keeps its mask while it's momentarily missing from enumeration, instead
    /// of being unhidden system-wide until it comes back. Cleared on app exit
    /// with the process; nothing persists it.
    hidhide_vidpid_cache: HashMap<String, (u16, u16)>,
    /// When each remembered pad was last seen missing from enumeration, and for
    /// how long the mask holds without `hidhide_sticky` (see
    /// `settings_window::HIDHIDE_BLIP_GRACE`). The gap a software replug makes —
    /// a Steam Controller's, the first time FlexInput hides it — runs a second
    /// and more, and the target set rebuilt from the pads present in the middle
    /// of it is EMPTY: the mask goes away, the pad is open to Steam again, and
    /// its return is a fresh hide, which replugs it again. The pad then
    /// appears and disappears in front of the user for as long as FlexInput
    /// runs. A pad that stays gone past the grace is unhidden as before.
    hidhide_gone_since: HashMap<String, std::time::Instant>,
    /// Session cache of `(vid, pid) → HID instance ids`, filled by each apply's
    /// worker thread (the SetupAPI lookup is slow, so it runs off the UI
    /// thread). Also only used by the paths that ride on the cache above (sticky
    /// masking, the blip grace): while the pad is away
    /// `instance_ids_to_hide` finds nothing, so without the remembered
    /// instance ids a "sticky" target would still fall out of the blacklist.
    /// Re-listing the id of an absent device is harmless — HidHide just holds
    /// the string, and the pad is masked the moment it comes back rather than
    /// being visible for the ~2 s until our next enumeration.
    hidhide_instance_cache: std::sync::Arc<std::sync::Mutex<HashMap<(u16, u16), Vec<String>>>>,
    bottom_panel_height: f32,
    /// Summed `mutation_gen` across all tabs as of the last crash-recovery
    /// snapshot write. The recovery snapshot (`recovery.json`) is rewritten
    /// only when this total changes between frames and no value gesture is in
    /// progress — i.e. once per settled edit, mirroring the undo commit-on-
    /// settle signal. Cheap idle frames never re-serialize. See
    /// `maybe_write_recovery_snapshot`.
    last_recovery_mutation_gen: u64,
    /// Whether the Virtual Devices (top) panel is collapsed (only its heading tab visible).
    virtual_panel_collapsed: bool,
    /// Whether the Physical Devices (bottom) panel is collapsed.
    physical_panel_collapsed: bool,
    /// Whether the Easy-mode left "Devices" panel is collapsed (folded to the
    /// left, leaving only its floating tab as the re-open button). Session-only,
    /// mirroring the Advanced device panels above.
    easy_left_panel_collapsed: bool,
    /// Whether to automatically switch to the tab whose bound_exe matches the foreground process.
    auto_switch: bool,
    /// Last foreground exe seen, used to avoid redundant switches.
    last_fg_exe: String,
    /// Whether the bind-to-process picker window is open.
    bind_window_open: bool,
    /// Search filter string for the bind window.
    bind_window_filter: String,
    /// Cached process list shown in the bind window.
    bind_window_procs: Vec<(String, String)>,
    /// Whether the HidHide configuration window is open.
    hidhide_window_open: bool,
    /// Search filter for the HidHide process picker.
    hidhide_filter: String,
    /// Running process list (full_path, exe_name, title) for HidHide whitelist picker.
    hidhide_proc_list: Vec<(String, String, String)>,
    /// Cached whitelist read from the HidHide driver; refreshed on window open and after edits.
    hidhide_whitelist: Vec<String>,
    sub_patch_editors: Vec<SubPatchEditor>,
    /// NodeIds of device.source nodes whose Device Calibration window is open.
    calibration_open: std::collections::HashSet<egui_snarl::NodeId>,
    /// App-level clipboard shared across all Canvas instances (outer tabs and SubPatchEditor
    /// inner canvases). Written whenever a copy action fires in any canvas.
    /// Read when the target canvas has no local clipboard (cross-boundary paste).
    app_clipboard: Option<ClipboardData>,
    /// True when app_clipboard was last written by an inner SubPatchEditor canvas.
    /// Used to force-seed the outer canvas clipboard so inner→outer paste works
    /// even when the outer canvas already has its own stale clipboard.
    app_clipboard_from_inner: bool,
    /// Last clipboard_gen seen from the active tab's outer canvas.
    /// Used to detect genuine user copies without comparing clipboard contents.
    last_outer_clipboard_gen: u64,
    // ── Processing thread shared state ────────────────────────────────────────
    proc_graph: flexinput_engine::ArcGraph,
    proc_device_signals: flexinput_engine::ArcSignals,
    proc_outputs: Arc<Mutex<ProcessingOutput>>,
    /// Resolved sink-bound feedback (rumble/lightbar) per `(device_id, pin)`,
    /// written by the processing thread. The UI reads it to RELAY live LED
    /// colours into displays (3D viewer LED strip) — never to route hardware.
    sink_bus: SinkBus,
    /// UI→engine source-block channel (config overlay, M3). The UI writes the
    /// physical device pins to suppress from the game while the config overlay
    /// is open; the processing thread zeroes them in `dev_sigs` each tick. The
    /// overlay's own navigation reads the RAW `last_signals`, so this never
    /// starves nav. See [`flexinput_engine::UiSourceBlock`].
    ui_source_block: flexinput_engine::UiSourceBlock,
    /// Last set written to `ui_source_block`, so `update()` only takes the write
    /// lock when the block set actually changes (device connect/disconnect or
    /// the overlay opening/closing) rather than every frame.
    ui_source_block_cache: std::collections::HashSet<(String, String)>,
    /// Debug builds only: the last overlay block decision logged, so a change
    /// prints one `[ui block]` line — which pins the focused tweak-pin asked to
    /// pass, how much nav keeps back, and whether a sweep reads the pad.
    #[cfg(debug_assertions)]
    ui_block_logged: Option<(Option<(String, String)>, String, bool)>,
    /// Physical buttons a gamepad shortcut currently owns, written by the
    /// shortcut watcher (`guide_watcher::owned_pins`). The engine blocks them
    /// from the game; gamepad nav masks them so a chord doesn't also navigate.
    shortcut_owned: flexinput_engine::UiSourceBlock,
    // ── I/O thread shared state ───────────────────────────────────────────────
    /// App-level shared pool of virtual output devices. Same instance of
    /// `virtual.xinput.0` is reused across every tab that references it.
    /// Membership is reconciled on workspace restore, patch load, and tab
    /// close (pruning).
    shared_virtual_devices: SharedDevicePool,
    /// Background worker for blocking device lifecycle ops (create / destroy /
    /// driver reinstall). Keeps the elevated-helper IPC off the UI thread so the
    /// app never freezes during device deploy/remove/install. See `device_ops`.
    device_ops: crate::device_ops::DeviceOpHandle,
    /// Device ids with an in-flight `Create` on the worker — so `reconcile`
    /// doesn't enqueue a duplicate before the first one lands in the pool.
    pending_device_ids: HashSet<String>,
    /// Device ids whose last `Create` failed — suppresses the per-frame reconcile
    /// from retrying every frame (which would spam the worker). Cleared when the
    /// device's canvas node goes away, so removing + re-adding retries.
    failed_device_ids: HashSet<String>,
    /// Set when the "Reinstall HIDMaestro drivers" button is clicked; shows the
    /// confirm dialog. Cleared on confirm/cancel.
    reinstall_confirm_open: bool,
    /// Set when the "Uninstall HIDMaestro drivers" button is clicked; shows the
    /// confirm dialog. Cleared on confirm/cancel.
    uninstall_confirm_open: bool,
    /// Last device-op error, shown briefly in Settings. Cleared on next op.
    last_device_op_error: Option<String>,
    /// One-shot: on a GPU-recovery relaunch we seed helper persistence ON so the
    /// reclaimed devices aren't wiped; we then restore the user's real setting
    /// once reclaim settles (after a grace window so reconcile has surely run),
    /// or unconditionally after a hard deadline so the temporary override can
    /// never stick (handled at the top of `update`, even while GPU-stalled).
    /// Runtime-only — never writes the saved setting. `Some((real_persist,
    /// armed_at))` until restored.
    gpu_recovery_restore_persist: Option<(bool, std::time::Instant)>,
    /// Set of virtual device IDs referenced by the *active tab's* canvas.
    /// The I/O thread routes signals only to devices whose id is in this
    /// set; devices owned by background tabs receive `reset_outputs()` each
    /// tick so they don't drive output. Rebuilt by `set_active_tab` and
    /// whenever the active tab's canvas changes.
    active_tab_device_ids: Arc<RwLock<HashSet<String>>>,
    /// Bypass flag: when true the I/O thread calls reset_outputs() instead of flush().
    io_bypass: Arc<AtomicBool>,
    /// Gamepad-UI-nav suppression: when true the I/O thread treats output like
    /// `io_bypass` (resets instead of flushing). Set each frame to
    /// `focused && any nav-enabled device active`, so mapped output is silenced
    /// while the controller drives FlexInput's own UI, and resumes the instant
    /// FlexInput loses focus. Raw input keeps publishing, so live graphs update.
    ui_nav_suppress: Arc<AtomicBool>,
    // ── MIDI watch thread shared state ────────────────────────────────────────
    /// MIDI device IDs (`midi_in:N` / `midi_out:N`) referenced by canvas
    /// device.source / device.sink nodes across all tabs. The MIDI watch
    /// thread reads this to decide which OS handles to keep open vs release.
    /// UI rebuilds it each frame from the current canvas state.
    pinned_midi_ids: Arc<RwLock<HashSet<String>>>,
    /// Set true to ask the MIDI watch thread to re-enumerate ports (manual refresh;
    /// we no longer poll periodically, to avoid disturbing the audio stack).
    midi_refresh_requested: Arc<AtomicBool>,
    // ── Panic mode ────────────────────────────────────────────────────────────
    /// User-configurable global shortcut to toggle all virtual output off.
    panic_shortcut: PanicShortcut,
    /// True while the panic shortcut is engaged. Forces io_bypass for the
    /// active tab regardless of normal bypass state, until the user toggles off.
    panic_active: bool,
    /// `panic_active` as it was last frame, to catch it changing however it changed.
    panic_was_active: bool,
    /// True when the shortcut button is in Learn mode (next chord captures).
    panic_learning: bool,
    /// Set by the global hotkey listener when the configured chord fires.
    /// UI consumes this each frame and toggles `panic_active`.
    panic_toggle_requested: Arc<AtomicBool>,
    /// Raised by the background shortcut watcher when the see-through chord
    /// fires; consumed each frame to flip `see_through_active`. See-through has
    /// no keyboard hotkey, so this is its only cross-thread toggle path.
    seethrough_toggle_requested: Arc<AtomicBool>,
    /// Live snapshot of the shortcut for the global hotkey listener thread.
    /// Updated whenever the user changes the binding.
    panic_shortcut_shared: Arc<RwLock<PanicShortcut>>,
    // ── Settings ──────────────────────────────────────────────────────────────
    /// User-configurable preferences persisted to settings.json. Mutated by the
    /// Settings window UI; persistence happens on change (debounced).
    settings: AppSettings,
    /// True while the Settings window is shown.
    settings_open: bool,
    /// UI scale picked on the Settings slider but not yet applied (`None` =
    /// slider shows the applied `settings.ui_scale`). Held apart so dragging
    /// doesn't rescale the window — and move the slider — under the pointer.
    ui_scale_pending: Option<f32>,
    /// True while the third-party licence viewer is shown. Independent of
    /// `settings_open` — it's opened from Credits but outlives the Settings
    /// window, so closing Settings doesn't yank the licence text away.
    licenses_open: bool,
    /// Index into `licenses::LICENSES` of the entry the viewer is showing.
    licenses_selected: usize,
    /// Bluetooth dongle panel — adapters, pairings, key file.
    bluetooth: bluetooth_window::BluetoothState,
    /// Cached "is any adapter visible", refreshed on the panel's own
    /// timer. Read every frame by the title bar, so it must not enumerate
    /// USB on the UI thread per frame.
    bluetooth_present: bool,
    /// Set when settings have changed and need to be written out at end of frame.
    settings_dirty: bool,
    /// Gamepad UI-navigation runtime state (per-device toggle, selection/edit
    /// level, cursor, Alt+Tab switcher). Runtime-only — not serialized.
    gamepad_nav: crate::gamepad_nav::GamepadNav,
    /// Live processing rate handed to the engine thread.
    sample_rate_hz: Arc<AtomicU32>,
    /// Live device polling rate handed to the I/O thread.
    polling_hz: Arc<AtomicU32>,
    /// Live virtual-device output rate handed to the I/O thread (0 = same as
    /// polling).
    output_hz: Arc<AtomicU32>,
    /// Global "route every pad through SDL" switch, shared with the I/O thread
    /// so the Settings toggle re-arbitrates backends live. Mirrors
    /// `app_settings.sdl_all_pads`.
    sdl_all_pads: Arc<AtomicBool>,
    /// Per-device measured polling rates (device_id → Hz). Written by the
    /// I/O thread, read by the canvas viewer to show live per-device Hz.
    pub device_rates: flexinput_engine::DeviceRates,
    /// Per-pin time-windowed scope rings (raw values + timestamps) for the
    /// calibration window. Populated by the I/O thread at polling Hz.
    pub scope_taps: flexinput_engine::ScopeTaps,
    /// Per-device snap-back spike filter settings (enabled, sensitivity 0..100).
    /// Written by the UI (calibration window) when the user toggles or drags
    /// the slider; read by the I/O thread each tick and pushed to backends.
    pub spike_filter_settings: Arc<RwLock<HashMap<String, (bool, f32, u8)>>>,
    /// Per-device measured resting gyro drift, deg/s on the device's rate
    /// axes — see `DeviceBackend::set_gyro_drift`.
    pub gyro_drift_settings: Arc<RwLock<HashMap<String, Option<[f32; 3]>>>>,
    /// Per-device click-jolt holds, read by the I/O thread each poll.
    pub click_gate_settings: flexinput_devices::click_gate::ClickGateSettings,
    /// Per-device default lightbar colour (`settings.led_defaults`), mirrored
    /// for the I/O thread, which sends it while nothing else drives the lightbar.
    led_defaults: Arc<RwLock<HashMap<String, [u8; 3]>>>,
    /// Learned raw-pad layouts (`settings.raw_pad_profiles`), mirrored for the
    /// I/O thread, whose SDL backend applies them. Replaced wholesale on an
    /// edit, so the backend can tell a change by pointer.
    raw_pad_profiles: Arc<RwLock<Arc<flexinput_core::raw_pad::RawPadProfiles>>>,
    /// Raw-pad models already looked up in the community controller
    /// database this session (`sync_raw_pad_profiles`), hit or miss.
    raw_db_tried: HashSet<String>,
    /// Pending rumble-ping requests, pushed by the UI when the user clicks a
    /// device-card icon. The I/O thread drains this each tick, starts a 200 ms
    /// rumble pulse on the named physical device, and stops it when it expires.
    pub ping_requests: Arc<Mutex<Vec<String>>>,
    // ── Always-on-top pin ────────────────────────────────────────────────
    /// Set by both the global keyboard hotkey thread and the Guide-button
    /// watcher thread when the user fires their configured pin toggle. The
    /// UI loop consumes it, flips `settings.pin_active`, and sends the
    /// matching `ViewportCommand::WindowLevel` so the change takes effect
    /// without waiting for the next mouse interaction.
    pin_toggle_requested: Arc<AtomicBool>,
    /// Live snapshot of the pin keyboard chord shared with the hotkey
    /// listener thread. Updated whenever the user re-binds in Settings.
    pin_shortcut_shared: Arc<RwLock<PinShortcut>>,
    /// Live snapshot of the background config-overlay chord watcher config
    /// (combo + press mode + gap). Republished from settings each frame; the
    /// watcher reads it each poll to summon the overlay while a game is focused.
    config_chord_cfg: Arc<RwLock<ChordWatchConfig>>,
    /// Devices currently selected for UI navigation (nav mode on), republished
    /// each frame for the background shortcut watcher's nav-only device filter.
    nav_enabled_devices: Arc<RwLock<HashSet<String>>>,
    /// The buttons the widget being worked in uses, on the pads driving nav, for the
    /// gamepad-shortcut watcher to leave alone (`publish_nav_claims`).
    nav_claims: Arc<RwLock<NavClaims>>,
    /// [`Self::pad_cals`] for the gamepad-shortcut watcher, republished when it changes, so
    /// a shortcut with a trigger in it presses where the trigger is calibrated to.
    shared_pad_cals: Arc<RwLock<HashMap<String, flexinput_engine::eval::PadCalibration>>>,
    /// True while the pin shortcut button is in Learn mode in Settings.
    pin_learning: bool,
    /// Raised by the overlay hotkey listener thread; the UI loop consumes
    /// it once per frame and flips the overlay's visible flag.
    overlay_toggle_requested: Arc<AtomicBool>,
    /// Live snapshot of the overlay keyboard chord shared with its hotkey
    /// listener thread. Updated whenever the user re-binds in Settings.
    overlay_shortcut_shared: Arc<RwLock<PinShortcut>>,
    /// True while the overlay shortcut button is in Learn mode in Settings.
    overlay_learning: bool,
    /// Raised by the CONFIG-overlay hotkey listener thread; consumed once per
    /// frame to flip the config overlay's visible flag (M3).
    config_overlay_toggle_requested: Arc<AtomicBool>,
    /// Raised by the gamepad-shortcut watcher; flips the phase tuner over the
    /// game (`phase_overlay`).
    phase_overlay_toggle_requested: Arc<AtomicBool>,
    /// Raised by the gamepad-shortcut watcher; flips the mappings visualiser over
    /// the pad (`mapping_overlay`).
    mappings_toggle_requested: Arc<AtomicBool>,
    /// Raised by the preview's Escape hotkey listener; consumed once per frame
    /// to close the preview. Registered only while it is visible (see
    /// [`crate::mapping_overlay::sync_esc_hotkey`]).
    mappings_esc_requested: Arc<AtomicBool>,
    /// Live snapshot of that chord: `key: None` (unregistered) while the
    /// preview is hidden, so a bare Escape is not a system-wide grab.
    mappings_esc_shortcut: Arc<RwLock<PinShortcut>>,
    /// A chip click in the mappings preview, walking to the editor where the
    /// mapping lives. See `step_jump`.
    pub(crate) jump_nav: Option<JumpNav>,
    /// Raised by the gamepad-shortcut watcher: the previous / next patch tab.
    tab_prev_requested: Arc<AtomicBool>,
    tab_next_requested: Arc<AtomicBool>,
    /// Live snapshot of the config-overlay chord shared with its listener thread.
    config_overlay_shortcut_shared: Arc<RwLock<PinShortcut>>,
    /// True while the config-overlay shortcut button is in Learn mode in Settings.
    config_overlay_learning: bool,
    /// Raised by the info-overlay EDIT-mode hotkey listener thread; consumed
    /// once per frame to flip the overlay's edit-mode flag (and show it).
    edit_overlay_toggle_requested: Arc<AtomicBool>,
    /// Live snapshot of the edit-overlay chord shared with its listener thread.
    edit_overlay_shortcut_shared: Arc<RwLock<PinShortcut>>,
    /// True while the edit-overlay shortcut button is in Learn mode in Settings.
    edit_overlay_learning: bool,
    /// HWND of whatever foreground window we left when the pin was last
    /// engaged. Used by the focus flip-flop feature to restore focus to
    /// that window so the user can immediately test their changes.
    /// Stored as `isize` because `HWND` is `!Send`.
    pin_prev_foreground_hwnd: Option<isize>,
    /// Continuously-tracked HWND of the most recent non-FlexInput
    /// foreground window. Sampled each frame from
    /// `process_list::foreground_hwnd()`. Used as the flip-flop target
    /// when the user toggles the pin — by the time they click our pin
    /// button, FlexInput itself is foreground, so we need a remembered
    /// pointer to the window that was foreground *before* that.
    pin_last_external_hwnd: Option<isize>,
    /// Deferred pin-off foreground handoff. On pin-off we must yield the
    /// foreground to another window, but doing it inside the same frame as
    /// `toggle_pin` races eframe's deferred `WindowLevel::Normal` viewport
    /// command (processed by winit *after* this frame), which re-activates
    /// us — the user sees the target app blink forward then FlexInput snap
    /// back. So we stash the target here and re-assert it for a few frames
    /// once the level change has settled. `Some((hwnd_or_0, frames_left))`;
    /// hwnd 0 means "no specific target — yield to whatever's beneath us".
    pin_pending_yield: Option<(isize, u8)>,
    /// The window was minimized when it was pinned, so unpinning minimizes it
    /// again. (KDE on Wayland can't tell an app it's minimized; KWin's pin
    /// script remembers there instead, see `kwin`.)
    pin_restore_minimized: bool,
    /// FlexInput's own HWND (set on first `update()` call by reading
    /// `eframe::Frame::window_handle()`). Used for direct Win32
    /// operations that can't be routed through eframe — dropping
    /// topmost synchronously on pin-off, applying the click-through
    /// layered-window style, and toggling `WS_EX_TRANSPARENT`. Stored
    /// as `isize` for `Send`-ness.
    self_hwnd: Option<isize>,
    /// Running `puffin_http` server. `Some` exactly while the Profiler
    /// toggle in Settings is on. Dropping the server stops the listener
    /// thread; we also call `puffin::set_scopes_on(false)` so the macros
    /// stop emitting events. Field exists in release too (so the struct
    /// layout doesn't drift between profiles) but is never assigned —
    /// `#[allow(dead_code)]` keeps the release warning down.
    #[allow(dead_code)]
    profiler_server: Option<puffin_http::Server>,
    /// Last bg_repaint_hz setting we logged. Debug-only — used to print
    /// the active rate exactly once per change so we can verify the
    /// slider is actually wired through to ctx.request_repaint_after.
    #[cfg(debug_assertions)]
    last_logged_repaint_hz: Option<u32>,
    main_window_freeze: WindowFreeze,
    /// The main window drew nothing last pass.
    root_kept_last_pass: bool,
    /// Input waiting for the frame that wakes a frozen main window.
    held_input: Vec<egui::Event>,
    /// Passes the main window must still draw, frozen or not.
    wake_passes: u8,
    last_full_pass: Option<std::time::Instant>,
    ui_passes: UiPassAcc,
    /// Last (theme, contrast bits, see_through_active, alpha bits) tuple
    /// applied to the egui style. The per-frame `apply_theme_and_contrast`
    /// call short-circuits when the tuple matches the current settings —
    /// avoids walking the entire egui Visuals on every vsync just to
    /// rewrite identical values. `None` means "never applied", which
    /// forces the first frame to push the initial style.
    theme_applied_for: Option<u64>,
    /// True once the GPU device was lost while FlexInput was NOT the foreground
    /// window. In this state the GUI is stalled (renders nothing) so we don't
    /// thrash relaunches against a game that owns the GPU; the input/engine
    /// threads keep running. Cleared by relaunching once FlexInput returns to
    /// the foreground. See the GPU-loss block at the top of `update`.
    gpu_stalled: bool,
}

/// egui temp-data key the current [`PanicShortcut`] is published under each frame.
pub(crate) const PANIC_SHORTCUT_KEY: &str = "fxi_panic_shortcut";

/// Keyboard-only shortcut for panic mode. Modifiers + non-modifier key.
/// Stored as serializable strings so it can be persisted to disk.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PanicShortcut {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
    /// egui::Key as Debug string (e.g. "Escape", "F8"). None means "unassigned".
    pub key: Option<String>,
}

impl Default for PanicShortcut {
    fn default() -> Self {
        // Ctrl+Backtick — `Backtick` is the egui Debug name for the
        // tilde / backtick key (US layout), unlikely to collide with shell or
        // game bindings while still being easy to mash blind.
        Self {
            ctrl: true,
            shift: false,
            alt: false,
            win: false,
            key: Some("Backtick".to_string()),
        }
    }
}

impl PanicShortcut {
    /// Human-readable label for the button face.
    pub fn label(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.win {
            parts.push("Win");
        }
        let key_raw = self.key.as_deref().unwrap_or("…");
        let key = match key_raw {
            "Backtick" => "~",
            other => other,
        };
        if parts.is_empty() {
            key.to_string()
        } else {
            format!("{}+{}", parts.join("+"), key)
        }
    }
}

impl FlexInputApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // Permanent breadcrumb: which GPU adapter + wgpu backend this instance
        // rendered on. Window-compositor symptoms (slow resize, stale frames on
        // restore) are backend/driver-specific, so the first diagnostic question
        // is always "what did wgpu pick?" — answer it in the log up front.
        if let Some(rs) = &cc.wgpu_render_state {
            let info = rs.adapter.get_info();
            eprintln!(
                "[gpu] adapter=\"{}\" backend={:?} type={:?} driver=\"{}\"",
                info.name, info.backend, info.device_type, info.driver_info
            );
            // Capture the negotiated surface format so the 3D controller
            // pipeline is built to match the render pass (else wgpu rejects
            // the draw with an incompatible-target validation error).
            crate::model::callback::set_target_format(rs.target_format);
        }
        setup_fonts(&cc.egui_ctx);
        // Install egui_extras image loaders so SVG images render inside nodes
        // and pinned sub-patch widgets. The svg feature pulls in resvg/usvg.
        egui_extras::install_image_loaders(&cc.egui_ctx);
        // Gamepad-nav glows yield to whatever window or popup covers their target.
        crate::widgets::install_nav_glow_cut(&cc.egui_ctx);
        // Plasma on Wayland ignores always-on-top; KWin keeps the overlays up.
        #[cfg(target_os = "linux")]
        crate::kwin::keep_overlays_above();
        let descriptors = all_modules().into_iter().map(|r| r.descriptor).collect();
        let backends = init_backends(flexinput_engine::raise_input_thread);
        let midi_backend = Arc::new(Mutex::new(Some(MidiBackend::new())));
        // Detect HidHide presence WITHOUT holding the control-device handle. A
        // persistently-held handle blocks the elevated helper from opening
        // HidHide's (exclusive) control device — observed as the helper reporting
        // "driver not present" even though detection here succeeds. So open
        // transiently, record presence, and drop the handle immediately. All WRITES
        // go through the helper; `self.hidhide` is opened on demand only while the
        // legacy HidHide window is in use (released when it closes).
        // Linux hides through its own helper (flexinput_devices::linux_hide),
        // which needs only pkexec.
        #[cfg(not(target_os = "linux"))]
        let hidhide_installed = HidHideClient::try_open().is_some();
        #[cfg(target_os = "linux")]
        let hidhide_installed = flexinput_devices::linux_hide::HideClient::available();
        let hidhide: Option<HidHideClient> = None;
        // Title-bar logo tile. Loaded from a pre-baked 256px PNG (rendered
        // from icon_v2.svg at build time) rather than rasterizing the SVG
        // here — the SVG's blur/color-matrix filters take tens of seconds
        // for resvg to rasterize, which previously stalled startup. The
        // 256px source downscales crisply to the ~30px tile via mipmaps.
        let logo_texture = eframe::icon_data::from_png_bytes(APP_ICON_PNG)
            .ok()
            .map(|icon| {
                // Pre-multiply alpha so blending at small render sizes doesn't
                // produce dark fringes around the logo's edges.
                let mut premul = Vec::with_capacity(icon.rgba.len());
                for px in icon.rgba.chunks_exact(4) {
                    let a = px[3] as u32;
                    premul.push((px[0] as u32 * a / 255) as u8);
                    premul.push((px[1] as u32 * a / 255) as u8);
                    premul.push((px[2] as u32 * a / 255) as u8);
                    premul.push(px[3]);
                }
                let image = egui::ColorImage::from_rgba_premultiplied(
                    [icon.width as usize, icon.height as usize],
                    &premul,
                );
                let opts = egui::TextureOptions {
                    magnification: egui::TextureFilter::Linear,
                    minification: egui::TextureFilter::Linear,
                    wrap_mode: egui::TextureWrapMode::ClampToEdge,
                    mipmap_mode: Some(egui::TextureFilter::Linear),
                };
                cc.egui_ctx.load_texture("app_logo", image, opts)
            });

        // ── Settings ──────────────────────────────────────────────────────
        // Loaded before threads spawn so the engine starts at the user's rate.
        let mut app_settings = settings::load_settings();
        crate::monitors::set_chosen(app_settings.overlay_monitor.clone());
        // Seed the HIDMaestro helper's persistence policy *before* any device is
        // created, so the helper's first `Hello` (and its orphan-cleanup
        // decision) reflects the user's setting. Off → helper removes leftovers
        // and tears down on app death; on → devices persist for reclaim.
        //
        // GPU-recovery boot: the prior (dead-GPU) process flipped the helper to
        // persist=on and left the virtual devices alive for us to reclaim. If we
        // seeded the real setting here and it's OFF, our first Hello would run the
        // startup wipe and destroy exactly those devices before reclaim. So on a
        // recovery boot we seed persist=ON now (no wipe, reclaim succeeds) and
        // restore the user's real setting once devices are reclaimed (below).
        #[cfg(windows)]
        {
            let gpu_recovery = std::env::var(crate::GPU_RECOVERY_ENV).is_ok();
            let seed_persist = gpu_recovery || app_settings.persist_virtual_devices;
            flexinput_hidmaestro::helper::set_persist(seed_persist);
        }
        // Migrate any previously-saved arbitrary polling rate to a valid step
        // (the slider is now quantized to whole-ms periods).
        app_settings.polling_hz = settings::snap_polling_hz(app_settings.polling_hz);
        app_settings.output_hz = settings::snap_output_hz(app_settings.output_hz);
        app_settings.output_sync_per_frame =
            settings::snap_output_sync_per_frame(app_settings.output_sync_per_frame);
        app_settings.output_sync_phase = app_settings
            .output_sync_phase
            .clamp(0.0, settings::OUTPUT_SYNC_PHASE_MAX);
        // UI scale: snap a hand-edited value to a step, then apply it as egui's
        // zoom factor (pixels_per_point = zoom × OS scale, so fonts rasterize at
        // the scaled resolution and stay sharp). The window already exists at
        // this point — created at zoom 1, which is why the persisted geometry is
        // stored in unzoomed units (see `persist_window_geometry`). Keyboard
        // zoom (Ctrl +/-/0) is turned off so this setting stays the one source
        // of truth for the scale.
        app_settings.ui_scale = settings::snap_ui_scale(app_settings.ui_scale);
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        cc.egui_ctx.set_zoom_factor(app_settings.ui_scale);
        let sample_rate_hz = Arc::new(AtomicU32::new(app_settings.effective_sample_rate_hz()));
        let polling_hz = Arc::new(AtomicU32::new(app_settings.polling_hz));
        let output_hz = Arc::new(AtomicU32::new(app_settings.output_hz));
        let sdl_all_pads = Arc::new(AtomicBool::new(app_settings.sdl_all_pads));
        // Mirror the virtual-mouse physical-suppression settings to the
        // flexinput-virtual globals the keymouse thread reads. Pushed again on
        // every Settings change (see the Settings panel handlers).
        flexinput_virtual::set_mouse_suppression_enabled(app_settings.mouse_suppression_enabled);
        flexinput_virtual::set_mouse_suppression_release_ms(app_settings.mouse_suppress_release_ms);
        // Experimental mixed-output braiding (read by both the I/O thread and the
        // keymouse thread via the shared phase clock in flexinput-virtual).
        flexinput_virtual::set_braid_enabled(app_settings.mixed_braid_enabled);
        flexinput_virtual::set_braid_rate_hz(app_settings.mixed_braid_rate_hz);
        // Register the user 3D-models directory (global setting) before any
        // viewer loads a model.
        crate::model::set_user_models_dir(
            app_settings
                .user_models_dir
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(std::path::PathBuf::from),
        );
        // …and the model's edge smoothing, so the first frame already builds its
        // pipeline and offscreen target at the user's sample count.
        crate::model::set_msaa_samples(app_settings.c3d_msaa.samples());
        // ⭐ Before any controller can try to reconnect. A pairing that lands
        // while this is still unset would write its link key to the working
        // directory, and the user would find the bond missing on the next
        // machine with nothing to explain it.
        flexinput_btle::keystore::set_dir(
            app_settings
                .bt_key_dir
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(std::path::PathBuf::from),
        );

        let proc_graph = flexinput_engine::new_arc_graph();
        let proc_device_signals = flexinput_engine::new_arc_signals();
        let proc_outputs = Arc::new(Mutex::new(ProcessingOutput::default()));
        let sink_bus: SinkBus = Arc::new(RwLock::new(HashMap::new()));
        let ui_source_block = flexinput_engine::new_ui_source_block();
        let shortcut_owned = flexinput_engine::new_ui_source_block();
        let shortcut_replay = flexinput_engine::new_ui_source_block();
        let engine_sync = flexinput_engine::EngineSync::new();
        spawn_processing_thread(
            Arc::clone(&proc_graph),
            Arc::clone(&proc_device_signals),
            Arc::clone(&proc_outputs),
            Arc::clone(&sink_bus),
            Arc::clone(&sample_rate_hz),
            Arc::clone(&ui_source_block),
            Arc::clone(&shortcut_owned),
            Arc::clone(&shortcut_replay),
            Arc::clone(&engine_sync),
        );

        // Restore workspace if the user opted in; otherwise start with one empty tab.
        let on_load_view = match app_settings.on_patch_load {
            settings::OnPatchLoad::Off => None,
            settings::OnPatchLoad::Center => Some(crate::canvas::PendingViewAction::Center),
            settings::OnPatchLoad::ZoomToFit => Some(crate::canvas::PendingViewAction::ZoomToFit),
        };
        let persisted_tab_to_patch = |pt: PersistedTab| -> PatchTab {
            let mut canvas = Canvas::new();
            canvas.snarl = pt.snarl;
            canvas.device_memory = pt.device_memory;
            canvas.layers = pt.layers;
            crate::canvas::migrate_loaded_snarl(&mut canvas.snarl);
            // Wipe any stale in-progress capture/learn state from saved
            // remapper-family nodes so a restored patch starts clean.
            clear_canvas_capture_state(&mut canvas);
            // Restored patches are conceptually "loaded" — honor the
            // on-patch-load camera setting so the saved view's
            // arbitrary pan/zoom doesn't strand the user off-canvas.
            canvas.pending_view_action = on_load_view;
            // Restore this tab's stable view salt (keys its pan/zoom). `0`
            // means a pre-existing workspace without the field — allocate a
            // fresh unique salt so old tabs don't all collapse onto one key.
            let view_salt = if pt.view_salt != 0 {
                pt.view_salt
            } else {
                crate::canvas::next_canvas_salt()
            };
            canvas.set_view_salt(view_salt);
            let easy_state = EasyState::restored(
                &canvas.snarl,
                pt.easy_preset_path,
                pt.easy_presets,
                pt.easy_shown,
            );
            // Re-materialize overlay/config pins that a sub-patch carries (from a
            // preset or an earlier attributed save) back onto the tab.
            let mut overlay = pt.overlay;
            let mut config = pt.config;
            crate::canvas::node::repair_runaway_items(&mut overlay.items);
            crate::canvas::node::repair_runaway_items(&mut config.items);
            crate::canvas::node::materialize_subpatch_overlays(
                &canvas.snarl,
                &mut overlay,
                &mut config,
            );
            PatchTab {
                title: pt.title,
                file_path: pt.file_path,
                bound_exes: pt.bound_exes,
                canvas,
                virtual_panel: VirtualDevicePanel::new(),
                bypassed: false,
                auto_bypass: pt.auto_bypass,
                easy_state,
                view_salt,
                overlay,
                config,
            }
        };
        // A crash-recovery snapshot takes precedence over the opt-in workspace:
        // its presence means the last run did NOT exit cleanly (a GPU-loss
        // relaunch or hard crash), so restoring it is how the relaunch becomes
        // seamless. It's consumed exactly once — deleted immediately after we
        // read it — and is honored regardless of `keep_workspace`. If absent,
        // we fall back to the opt-in workspace, then to one empty tab.
        //
        // Each arm yields `(tabs, active_tab)` so we reopen on the tab the user
        // left rather than always snapping back to tab 0. The persisted
        // `active_tab` is clamped against the restored tab count below.
        let (tabs, restored_active_tab): (Vec<PatchTab>, usize) =
            if let Some(ws) = settings::load_recovery().filter(|ws| !ws.tabs.is_empty()) {
                eprintln!(
                    "Restoring {} tab(s) from crash-recovery snapshot.",
                    ws.tabs.len()
                );
                settings::delete_recovery();
                let active = ws.active_tab;
                (
                    ws.tabs.into_iter().map(persisted_tab_to_patch).collect(),
                    active,
                )
            } else if app_settings.keep_workspace {
                match settings::load_workspace() {
                    Some(ws) if !ws.tabs.is_empty() => {
                        let active = ws.active_tab;
                        (
                            ws.tabs.into_iter().map(persisted_tab_to_patch).collect(),
                            active,
                        )
                    }
                    _ => (vec![PatchTab::new_untitled(1)], 0),
                }
            } else {
                (vec![PatchTab::new_untitled(1)], 0)
            };
        // `tabs` is guaranteed non-empty here (every arm yields ≥1 tab).
        let active_tab = restored_active_tab.min(tabs.len() - 1);
        let shared_devices = Arc::new(RwLock::new(Vec::<PhysicalDevice>::new()));
        let shared_midi_devices = Arc::new(RwLock::new(Vec::<PhysicalDevice>::new()));
        let pinned_midi_ids = Arc::new(RwLock::new(HashSet::<String>::new()));
        // Set by the "Refresh MIDI" button to ask the watch thread to re-enumerate
        // (we no longer poll, to avoid periodic wdmaud/audio disruption).
        let midi_refresh_requested = Arc::new(AtomicBool::new(false));
        let io_bypass = Arc::new(AtomicBool::new(false));
        let ui_nav_suppress = Arc::new(AtomicBool::new(false));

        // App-level shared virtual-device pool. Reconciled from every
        // restored tab's canvas so re-opening the app brings back the
        // devices each patch requires (no duplicates: a single shared
        // instance per device id).
        let shared_virtual_devices: SharedDevicePool =
            Arc::new(Mutex::new(Vec::<Box<dyn VirtualDevice>>::new()));

        // Background worker for device lifecycle ops — spawned before the first
        // reconcile so even startup device creation runs off the UI thread (the
        // window appears immediately; pads pop in as the worker finishes them).
        let device_ops = crate::device_ops::spawn(cc.egui_ctx.clone());
        let mut pending_device_ids: HashSet<String> = HashSet::new();
        {
            // Enqueue (don't build inline) every device the restored tabs need.
            let mut needed: Vec<String> = Vec::new();
            for tab in &tabs {
                for id in snarl_virtual_device_ids(&tab.canvas.snarl) {
                    if !needed.contains(&id) {
                        needed.push(id);
                    }
                }
            }
            for id in needed {
                if pending_device_ids.insert(id.clone()) {
                    let _ = device_ops
                        .tx
                        .send(crate::device_ops::DeviceOp::Create { device_id: id });
                }
            }
        }

        // Active-tab device id filter — I/O thread only ticks devices
        // whose id is in this set. Seeded from the *restored* active tab's
        // canvas (not tab 0) so its virtual pads are live immediately on
        // launch, before any manual tab interaction.
        let active_tab_device_ids: Arc<RwLock<HashSet<String>>> = Arc::new(RwLock::new(
            snarl_virtual_device_ids(&tabs[active_tab].canvas.snarl)
                .into_iter()
                .collect(),
        ));

        let device_rates = flexinput_engine::new_device_rates();
        let scope_taps = flexinput_engine::new_scope_taps();
        // Seeded from the saved graph, so a pad's spike-filter settings reach
        // it from launch — not only once its Calibration window is opened,
        // which is what pushes them while it is open.
        let spike_filter_settings: Arc<RwLock<HashMap<String, (bool, f32, u8)>>> = {
            let mut seed: HashMap<String, (bool, f32, u8)> = HashMap::new();
            for tab in &tabs {
                for (_, node) in tab.canvas.snarl.node_ids() {
                    if node.module_id != "device.source"
                        || !["spike_suppress", "spike_sensitivity", "spike_window"]
                            .iter()
                            .any(|k| node.params.contains_key(*k))
                    {
                        continue;
                    }
                    let Some(dev) = node.params.get("device_id").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    seed.insert(
                        dev.to_string(),
                        crate::panels::calibration::spike_params(&node.params),
                    );
                }
            }
            Arc::new(RwLock::new(seed))
        };
        // Seeded the same way, for the same reason.
        let click_gate_settings: flexinput_devices::click_gate::ClickGateSettings = {
            let mut seed = HashMap::new();
            for tab in &tabs {
                for (_, node) in tab.canvas.snarl.node_ids() {
                    if node.module_id != "device.source"
                        || !node.params.contains_key("click_gate_buttons")
                    {
                        continue;
                    }
                    let Some(dev) = node.params.get("device_id").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    seed.insert(
                        dev.to_string(),
                        Arc::new(crate::panels::calibration::click_gate_params(&node.params)),
                    );
                }
            }
            Arc::new(RwLock::new(seed))
        };
        // ⭐ Seeded from the SAVED graph, not left empty for the calibration
        // window to fill.
        //
        // A drift measurement costs the user a minute of sitting still, so it
        // has to survive a restart without them going and looking at it again.
        // The value lives on the device node as `gyro_field_drift`; this walks
        // every tab's graph once at startup and republishes what is already
        // there, so a controller that connects five minutes later still gets
        // its calibration.
        let gyro_drift_settings: Arc<RwLock<HashMap<String, Option<[f32; 3]>>>> = {
            let mut seed: HashMap<String, Option<[f32; 3]>> = HashMap::new();
            for tab in &tabs {
                for (_, node) in tab.canvas.snarl.node_ids() {
                    if node.module_id != "device.source" {
                        continue;
                    }
                    let Some(dev) = node.params.get("device_id").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let Some(arr) = node
                        .params
                        .get("gyro_field_drift")
                        .and_then(|v| v.as_array())
                    else {
                        continue;
                    };
                    if arr.len() != 3 {
                        continue;
                    }
                    let mut d = [0.0f32; 3];
                    for (i, v) in arr.iter().enumerate() {
                        d[i] = v.as_f64().unwrap_or(0.0) as f32;
                    }
                    seed.insert(dev.to_string(), Some(d));
                }
            }
            Arc::new(RwLock::new(seed))
        };
        let ping_requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let led_defaults: Arc<RwLock<HashMap<String, [u8; 3]>>> =
            Arc::new(RwLock::new(app_settings.led_defaults.clone()));
        let raw_pad_profiles: Arc<RwLock<Arc<flexinput_core::raw_pad::RawPadProfiles>>> =
            Arc::new(RwLock::new(Arc::new(app_settings.raw_pad_profiles.clone())));
        spawn_io_thread(
            backends,
            Arc::clone(&midi_backend),
            Arc::clone(&proc_device_signals),
            Arc::clone(&sink_bus),
            Arc::clone(&shared_virtual_devices),
            Arc::clone(&active_tab_device_ids),
            Arc::clone(&io_bypass),
            Arc::clone(&ui_nav_suppress),
            Arc::clone(&shared_devices),
            Arc::clone(&shared_midi_devices),
            Arc::clone(&polling_hz),
            Arc::clone(&output_hz),
            Arc::clone(&device_rates),
            Arc::clone(&scope_taps),
            Arc::clone(&spike_filter_settings),
            Arc::clone(&gyro_drift_settings),
            Arc::clone(&click_gate_settings),
            Arc::clone(&sdl_all_pads),
            Arc::clone(&ping_requests),
            Arc::clone(&led_defaults),
            Arc::clone(&raw_pad_profiles),
            Arc::clone(&engine_sync),
        );

        spawn_midi_watch_thread(
            Arc::clone(&midi_backend),
            Arc::clone(&pinned_midi_ids),
            Arc::clone(&shared_midi_devices),
            Arc::clone(&midi_refresh_requested),
        );

        // ── Panic-mode state ──────────────────────────────────────────────
        let panic_shortcut = load_panic_shortcut().unwrap_or_default();
        let panic_toggle_requested = Arc::new(AtomicBool::new(false));
        let panic_shortcut_shared = Arc::new(RwLock::new(panic_shortcut.clone()));
        spawn_panic_hotkey_listener(
            Arc::clone(&panic_shortcut_shared),
            Arc::clone(&panic_toggle_requested),
        );

        // ── Always-on-top pin state ──────────────────────────────────────
        // Both the keyboard hotkey thread and the Guide-button watcher
        // raise the same `pin_toggle_requested` flag so the UI loop has a
        // single edge to consume each frame.
        let pin_toggle_requested = Arc::new(AtomicBool::new(false));
        let pin_shortcut_shared = Arc::new(RwLock::new(app_settings.pin_shortcut.clone()));
        // Background gamepad-shortcut watcher config: the user's assigned combos
        // /modes/gaps, detected globally so shortcuts fire while a game holds
        // focus. Republished from settings each frame (nav-only gating resolved
        // in `chord_watch_config_from`). Drives the toggle flags below.
        let config_chord_cfg = Arc::new(RwLock::new(chord_watch_config_from(&app_settings)));
        let nav_enabled_devices = Arc::new(RwLock::new(HashSet::new()));
        let nav_claims = Arc::new(RwLock::new(NavClaims::default()));
        let shared_pad_cals = Arc::new(RwLock::new(HashMap::new()));
        let seethrough_toggle_requested = Arc::new(AtomicBool::new(false));
        spawn_pin_hotkey_listener(
            crate::pin_hotkey::HOTKEY_ID_PIN,
            "pin-hotkey",
            Arc::clone(&pin_shortcut_shared),
            Arc::clone(&pin_toggle_requested),
        );
        // Info-overlay visibility hotkey — same listener pattern, own id.
        let overlay_toggle_requested = Arc::new(AtomicBool::new(false));
        let overlay_shortcut_shared = Arc::new(RwLock::new(app_settings.overlay_shortcut.clone()));
        spawn_pin_hotkey_listener(
            crate::pin_hotkey::HOTKEY_ID_OVERLAY,
            "overlay-hotkey",
            Arc::clone(&overlay_shortcut_shared),
            Arc::clone(&overlay_toggle_requested),
        );
        // Config-overlay visibility hotkey — same pattern, own id (M3).
        let config_overlay_toggle_requested = Arc::new(AtomicBool::new(false));
        let config_overlay_shortcut_shared =
            Arc::new(RwLock::new(app_settings.config_overlay_shortcut.clone()));
        spawn_pin_hotkey_listener(
            crate::pin_hotkey::HOTKEY_ID_CONFIG,
            "config-overlay-hotkey",
            Arc::clone(&config_overlay_shortcut_shared),
            Arc::clone(&config_overlay_toggle_requested),
        );
        // Info-overlay EDIT-mode hotkey — same pattern, own id.
        let edit_overlay_toggle_requested = Arc::new(AtomicBool::new(false));
        let edit_overlay_shortcut_shared =
            Arc::new(RwLock::new(app_settings.edit_overlay_shortcut.clone()));
        spawn_pin_hotkey_listener(
            crate::pin_hotkey::HOTKEY_ID_OVERLAY_EDIT,
            "overlay-edit-hotkey",
            Arc::clone(&edit_overlay_shortcut_shared),
            Arc::clone(&edit_overlay_toggle_requested),
        );
        // The phase tuner has only its gamepad shortcut.
        let phase_overlay_toggle_requested = Arc::new(AtomicBool::new(false));
        // Likewise the mappings visualiser.
        let mappings_toggle_requested = Arc::new(AtomicBool::new(false));
        // Escape closes it. A bare Escape is a system-wide grab, so the chord
        // starts unregistered and is filled in by `sync_esc_hotkey` while the
        // preview is up.
        let mappings_esc_requested = Arc::new(AtomicBool::new(false));
        let mappings_esc_shortcut = Arc::new(RwLock::new(PinShortcut {
            ctrl: false,
            shift: false,
            alt: false,
            win: false,
            key: None,
        }));
        spawn_pin_hotkey_listener(
            crate::pin_hotkey::HOTKEY_ID_MAPPINGS,
            "mappings-esc-hotkey",
            Arc::clone(&mappings_esc_shortcut),
            Arc::clone(&mappings_esc_requested),
        );
        let tab_prev_requested = Arc::new(AtomicBool::new(false));
        let tab_next_requested = Arc::new(AtomicBool::new(false));
        spawn_chord_watcher(
            Arc::clone(&config_chord_cfg),
            ShortcutToggles {
                seethrough: Arc::clone(&seethrough_toggle_requested),
                panic: Arc::clone(&panic_toggle_requested),
                overlay: Arc::clone(&overlay_toggle_requested),
                pin: Arc::clone(&pin_toggle_requested),
                config: Arc::clone(&config_overlay_toggle_requested),
                phase: Arc::clone(&phase_overlay_toggle_requested),
                mappings: Arc::clone(&mappings_toggle_requested),
                tab_prev: Arc::clone(&tab_prev_requested),
                tab_next: Arc::clone(&tab_next_requested),
            },
            Arc::clone(&nav_enabled_devices),
            Arc::clone(&shared_pad_cals),
            Arc::clone(&nav_claims),
            Arc::clone(&proc_device_signals),
            Arc::clone(&shortcut_owned),
            shortcut_replay,
        );
        // Seed the see-through data slot so the eye button reflects the
        // persisted value on first frame.
        cc.egui_ctx.data_mut(|d| {
            d.insert_temp(
                egui::Id::new(crate::canvas::SEE_THROUGH_DATA_KEY),
                app_settings.see_through_active,
            );
        });
        // Same for the info overlay's visible flag (▣ toggle).
        if app_settings.overlay_visible {
            crate::overlay::set_overlay_visible(&cc.egui_ctx, true);
        }
        // And the config overlay's visible flag (M3).
        if app_settings.config_overlay_visible {
            crate::config_overlay::set_config_overlay_visible(&cc.egui_ctx, true);
        }

        // Pick `next_untitled` high enough that any restored "Untitled N" tab
        // doesn't collide with a freshly-created one.
        let next_untitled = tabs
            .iter()
            .filter_map(|t| {
                t.title.strip_prefix("Untitled").and_then(|rest| {
                    rest.trim().parse::<u32>().ok().or_else(|| {
                        if rest.is_empty() {
                            Some(1)
                        } else {
                            None
                        }
                    })
                })
            })
            .max()
            .map(|n| n + 1)
            .unwrap_or(2);

        let mut app = Self {
            engine: Engine::new(),
            tabs,
            active_tab,
            next_untitled,
            descriptors,
            midi_backend,
            devices: vec![],
            shared_devices,
            last_signals: HashMap::new(),
            pad_cals: HashMap::new(),
            warmup_handled: HashSet::new(),
            warmup_seen: HashMap::new(),
            takeover: None,
            last_sink_bus: HashMap::new(),
            eval_cache: HashMap::new(),
            logo_texture,
            hidhide,
            hidhide_installed,
            #[cfg(target_os = "linux")]
            linux_hide: Default::default(),
            hidhide_last_active: None,
            hidhide_last_targets: Vec::new(),
            hidhide_auto_ids: HashSet::new(),
            hidhide_kept_report: std::sync::Arc::new(std::sync::Mutex::new(None)),
            hidhide_replug_report: std::sync::Arc::new(std::sync::Mutex::new(None)),
            hidhide_cycled: None,
            notices: Vec::new(),
            hidhide_started: std::time::Instant::now(),
            hidhide_dirty: true, // reconcile once at startup (apply default-on masking)
            hidhide_last_device_sig: 0,
            hidhide_last_reconcile: std::time::Instant::now(),
            hidhide_vidpid_cache: HashMap::new(),
            hidhide_gone_since: HashMap::new(),
            hidhide_instance_cache: std::sync::Arc::new(std::sync::Mutex::new(HashMap::new())),
            bottom_panel_height: 220.0,
            // Seeded below from the restored tabs so the first frame doesn't
            // pointlessly rewrite the recovery snapshot we may have just loaded.
            last_recovery_mutation_gen: 0,
            virtual_panel_collapsed: false,
            physical_panel_collapsed: false,
            easy_left_panel_collapsed: false,
            auto_switch: false,
            last_fg_exe: String::new(),
            bind_window_open: false,
            bind_window_filter: String::new(),
            bind_window_procs: vec![],
            hidhide_window_open: false,
            hidhide_filter: String::new(),
            hidhide_proc_list: vec![],
            hidhide_whitelist: vec![],
            sub_patch_editors: vec![],
            calibration_open: std::collections::HashSet::new(),
            app_clipboard: None,
            app_clipboard_from_inner: false,
            last_outer_clipboard_gen: 0,
            proc_graph,
            proc_device_signals,
            proc_outputs,
            sink_bus: Arc::clone(&sink_bus),
            ui_source_block,
            ui_source_block_cache: std::collections::HashSet::new(),
            #[cfg(debug_assertions)]
            ui_block_logged: None,
            shortcut_owned,
            shared_virtual_devices,
            device_ops,
            pending_device_ids,
            failed_device_ids: HashSet::new(),
            reinstall_confirm_open: false,
            uninstall_confirm_open: false,
            last_device_op_error: None,
            gpu_recovery_restore_persist: {
                #[cfg(windows)]
                {
                    if std::env::var(crate::GPU_RECOVERY_ENV).is_ok() {
                        Some((
                            app_settings.persist_virtual_devices,
                            std::time::Instant::now(),
                        ))
                    } else {
                        None
                    }
                }
                #[cfg(not(windows))]
                {
                    None
                }
            },
            active_tab_device_ids,
            io_bypass,
            ui_nav_suppress,
            pinned_midi_ids,
            midi_refresh_requested,
            panic_shortcut: panic_shortcut.clone(),
            panic_active: false,
            panic_was_active: false,
            panic_learning: false,
            panic_toggle_requested,
            seethrough_toggle_requested,
            panic_shortcut_shared,
            settings: app_settings,
            settings_open: false,
            ui_scale_pending: None,
            licenses_open: false,
            licenses_selected: 0,
            bluetooth: Default::default(),
            bluetooth_present: false,
            settings_dirty: false,
            gamepad_nav: crate::gamepad_nav::GamepadNav::default(),
            sample_rate_hz,
            polling_hz,
            output_hz,
            sdl_all_pads,
            device_rates,
            scope_taps,
            spike_filter_settings,
            gyro_drift_settings,
            click_gate_settings,
            led_defaults,
            raw_pad_profiles,
            raw_db_tried: HashSet::new(),
            ping_requests,
            pin_toggle_requested,
            pin_shortcut_shared,
            config_chord_cfg,
            nav_enabled_devices,
            nav_claims,
            shared_pad_cals,
            pin_learning: false,
            overlay_toggle_requested,
            overlay_shortcut_shared,
            overlay_learning: false,
            config_overlay_toggle_requested,
            phase_overlay_toggle_requested,
            mappings_toggle_requested,
            mappings_esc_requested,
            mappings_esc_shortcut,
            jump_nav: None,
            tab_prev_requested,
            tab_next_requested,
            config_overlay_shortcut_shared,
            config_overlay_learning: false,
            edit_overlay_toggle_requested,
            edit_overlay_shortcut_shared,
            edit_overlay_learning: false,
            pin_prev_foreground_hwnd: None,
            pin_last_external_hwnd: None,
            pin_pending_yield: None,
            pin_restore_minimized: false,
            self_hwnd: None,
            profiler_server: None,
            #[cfg(debug_assertions)]
            last_logged_repaint_hz: None,
            main_window_freeze: WindowFreeze::default(),
            root_kept_last_pass: false,
            held_input: Vec::new(),
            wake_passes: 0,
            last_full_pass: None,
            ui_passes: UiPassAcc::default(),
            theme_applied_for: None,
            // If the panic hook relaunched us because the GPU was lost while a
            // game owned it (FlexInput backgrounded), boot straight into the
            // stall so we don't render against the game-held device and loop.
            gpu_stalled: std::env::var(crate::GPU_STALL_ENV).is_ok(),
        };
        // Seed the recovery dirty-signal from the restored tabs so the first
        // frame doesn't immediately rewrite the snapshot we may have just
        // loaded (the restored tabs already carry their mutation_gen).
        app.last_recovery_mutation_gen = app.total_mutation_gen();
        app
    }
}

impl eframe::App for FlexInputApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.hold_input_for_frozen_window(ctx, raw_input);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Tell puffin a new frame began. Cheap when scopes are off (atomic
        // check); only does real work while the profiler toggle is on.
        puffin::GlobalProfiler::lock().new_frame();
        puffin::profile_function!();

        if self.frozen_pass_can_wait(ctx) {
            self.ui_passes.waited();
            return;
        }
        let pass_start = std::time::Instant::now();
        self.last_full_pass = Some(pass_start);
        if !self.held_input.is_empty() {
            ctx.request_repaint();
        }

        // Publish this frame's macro-port table so mapping-card chips, the
        // KB/M picker, and Touch Zones' analog-output checks can resolve
        // "macro:{id}" pins to names/icons/types anywhere without threading
        // the table through signatures.
        // The `@Name`s JSM configs use but no port answers to get one — before
        // the table goes out, so they resolve on the next compile.
        self.sync_jsm_macro_ports(ctx);
        crate::macro_icons::publish_registry(std::sync::Arc::new(self.macro_display_entries()));
        {
            let canvas = &self.tabs[self.active_tab].canvas;
            crate::macro_icons::publish_layer_registry(std::sync::Arc::new(
                crate::layers::display_entries(&canvas.layers, &canvas.snarl),
            ));
            // Values layers showed that were edited where they showed: the layers'.
            let edits = crate::layers::take_layer_edits(ctx);
            let canvas = &mut self.tabs[self.active_tab].canvas;
            for (layer, prefix, path, key, value) in edits {
                canvas.edit_layer_value(&layer, &prefix, &path, &key, value);
            }
            let canvas = &self.tabs[self.active_tab].canvas;
            // What the layers on, the one a chip previews and the one being edited
            // change, for the canvas and the pins to tint in their colours. A held
            // layer's live level blends what it shows, so an analog card half-pulled
            // previews its change half-in - it follows the engine's published levels,
            // and the frame-by-frame repaint a live canvas asks for carries it.
            let active = flexinput_engine::active_layers();
            let levels = flexinput_engine::active_layer_levels();
            let preview = crate::layers::previewed(ctx);
            crate::layers::publish_tints(ctx, canvas.layer_tints(&active, &levels, preview.as_deref()));
            crate::layers::publish_layer_list(
                ctx,
                crate::layers::layer_infos(&canvas.layers, &canvas.snarl),
            );
        }
        // The layout grid: take what the zoom toolbar's grid menu changed last
        // frame, then publish the settings for it and the grid for every canvas.
        if let Some(edited) = crate::canvas::canvas_grid_settings(ctx) {
            if edited != self.settings.canvas_grid {
                self.settings.canvas_grid = edited;
                self.settings_dirty = true;
            }
        }
        crate::canvas::set_canvas_grid_settings(ctx, self.settings.canvas_grid);
        crate::canvas::set_canvas_grid(ctx, self.settings.canvas_grid.layout());

        // ── GPU-recovery persist safety net ──────────────────────────────
        // On a GPU-loss relaunch the helper's persistence was forced ON so the
        // devices kept alive across the relaunch aren't wiped before reclaim.
        // This is a TEMPORARY RUNTIME override (`set_persist`) — it never writes
        // the saved `persist_virtual_devices` setting. Hand the helper back the
        // user's REAL setting as soon as reclaim settles, OR — as a hard backstop
        // — after a bounded deadline even if it never settles (failed reclaim,
        // empty-but-pending, or a stall/crash boot). Runs FIRST, ahead of the
        // stall early-return below, so a stalled child still reverts instead of
        // stranding persist=on and leaking the virtual devices on close. It only
        // ever restores to the user's setting; it does not change it.
        #[cfg(windows)]
        if let Some((real_persist, armed_at)) = self.gpu_recovery_restore_persist {
            let elapsed = armed_at.elapsed();
            // Grace before deciding "nothing to reclaim" (startup reconcile must
            // have enqueued its reclaim creates first); hard deadline is the
            // backstop so the override can never stick.
            const GRACE: std::time::Duration = std::time::Duration::from_secs(3);
            const HARD_DEADLINE: std::time::Duration = std::time::Duration::from_secs(15);
            let settled = elapsed >= GRACE && {
                let pool_has = !self.shared_virtual_devices.lock().unwrap().is_empty();
                pool_has || self.pending_device_ids.is_empty()
            };
            if settled || elapsed >= HARD_DEADLINE {
                flexinput_hidmaestro::helper::set_persist(real_persist);
                self.gpu_recovery_restore_persist = None;
                eprintln!(
                    "[gpu-recovery] restored persist={real_persist} ({})",
                    if settled {
                        "reclaim settled"
                    } else {
                        "hard deadline"
                    }
                );
            }
        }

        // ── GPU-loss recovery ────────────────────────────────────────────
        // The vendored egui-wgpu raises this flag (instead of panicking) when
        // the graphics device is lost mid-frame — a fullscreen game resetting
        // the device, a driver TDR, or VRAM exhaustion. eframe 0.33 can't
        // rebuild the device in place, so the ultimate fix is to relaunch a
        // fresh process; the recovery snapshot makes that seamless.
        //
        // BUT relaunching *while a game owns the GPU* is futile and harmful:
        // the game holds the device (fullscreen flip / exclusive), so every
        // fresh process loses it again immediately and we thrash — the UI only
        // becomes usable once the game exits, and each teardown briefly
        // interrupts input forwarding. The input + engine pipeline runs on
        // independent threads (device-io / processing) that DON'T need the GPU,
        // so when FlexInput isn't the foreground window we instead STALL the
        // GUI: render nothing, keep those threads (and virtual devices / rumble
        // forwarding) alive, and defer the relaunch until FlexInput is
        // foreground again (user alt-tabbed back, or the game exited). GUI
        // latency while backgrounded doesn't matter; uninterrupted input does.
        if self.gpu_stalled {
            // Already stalled. If we're back in foreground, rebuild the UI now;
            // otherwise keep idling (don't render — see below).
            let foreground = crate::process_list::foreground_exe().is_none();
            // The device may re-latch the flag on each polled present; clear it
            // so a future genuine loss is still observable.
            eframe::egui_wgpu::GPU_LOST.store(false, std::sync::atomic::Ordering::SeqCst);
            if foreground {
                eprintln!("GPU stall: FlexInput foreground again — relaunching to rebuild UI.");
                settings::save_recovery(&self.build_persisted_workspace());
                settings::save_settings(&self.settings);
                crate::relaunch_self_and_exit();
            }
            // Stay stalled: poll a few times a second for foreground return.
            // Returning here builds no UI this frame, so egui emits no shapes
            // and no texture deltas — the present is a safe no-op on the dead
            // device (the buffer-staging guards skip; the texture path isn't
            // reached because nothing changed).
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            return;
        }
        if eframe::egui_wgpu::GPU_LOST.load(std::sync::atomic::Ordering::SeqCst) {
            let foreground = crate::process_list::foreground_exe().is_none();
            if foreground {
                // We're the focused window — the user is looking at the UI, so
                // rebuild it immediately via relaunch.
                eprintln!(
                    "GPU device lost (foreground) — saving recovery snapshot and relaunching."
                );
                settings::save_recovery(&self.build_persisted_workspace());
                settings::save_settings(&self.settings);
                crate::relaunch_self_and_exit();
            }
            // A game (or other app) owns the GPU. Enter the stall instead of
            // relaunching into a loop. Persist a snapshot once so a hard crash
            // during the stall still recovers, then idle the GUI.
            eprintln!("GPU device lost (backgrounded) — stalling GUI; input/engine keep running.");
            settings::save_recovery(&self.build_persisted_workspace());
            settings::save_settings(&self.settings);
            eframe::egui_wgpu::GPU_LOST.store(false, std::sync::atomic::Ordering::SeqCst);
            self.gpu_stalled = true;
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            return;
        }

        // ── Apply finished device-ops worker results ─────────────────────
        // Pushes freshly-built virtual devices into the shared pool (and clears
        // in-flight markers). Done before anything reads the pool this frame.
        self.drain_device_op_results();

        // Keep the I/O thread's active-tab device-id filter current every frame.
        // This set gates which virtual devices have their feedback (rumble/FFB)
        // routed into the graph. It was previously refreshed only on canvas
        // events, so for a device acting purely as a feedback SOURCE the set
        // could stay stale and its rumble never reached the physical pad. The
        // refresh is change-guarded internally (cheap when nothing changed), so
        // a per-frame call doesn't contend with the I/O thread in the steady
        // state.
        self.refresh_active_tab_device_ids();

        // The engine's rate can follow the polling and output rates, so it's
        // worked out here rather than where any one of them is edited. So is
        // display-synced output, which the Settings window and the gamepad
        // panel both edit.
        flexinput_virtual::display_clock::set_sync(self.settings.output_sync());
        self.sample_rate_hz
            .store(self.settings.effective_sample_rate_hz(), Ordering::Relaxed);

        // ── Visibility / focus state ────────────────────────────────────
        // Tracked here, consumed by the repaint-scheduling code at the
        // tail of update(). When minimized OR unfocused, we cap the
        // base repaint rate at 5 Hz regardless of the user's Settings →
        // Repaint rate, but the logic of the pass still runs — gamepad-nav
        // cursor moves, the focus-flip handoff to a virtual output, etc.
        // Skipping the pass entirely broke gamepad-nav → virtual-output
        // transitions. Only the drawing can go (`WindowFreeze`).
        let vp_minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let vp_focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        let bg_throttle = vp_minimized || !vp_focused;
        // Renderer-internal `request_repaint_throttled()` calls (scope
        // tracers, marquee animations, glow effects, etc.) skip when
        // this flag is set. We ONLY suppress while the window is in the
        // background — when focused, the user wants smooth visuals and
        // every animation gets vsync. When backgrounded, the user's
        // bg_repaint_hz dictates the rate and inner repaint requests
        // are short-circuited at the source.
        REPAINT_SUPPRESSED.store(bg_throttle, Ordering::Relaxed);

        // The panic shortcut, for the mapping bodies that learn a key output
        // without having it passed down (Touch Zones and its siblings).
        ctx.data_mut(|d| {
            d.insert_temp(
                egui::Id::new(PANIC_SHORTCUT_KEY),
                self.panic_shortcut.clone(),
            )
        });

        // Cache our own HWND on the first frame we have one. We need it
        // for direct Win32 work that can't go through eframe: dropping
        // our topmost synchronously, applying click-through, etc.
        #[cfg(windows)]
        if self.self_hwnd.is_none() {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = _frame.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    self.self_hwnd = Some(w.hwnd.get() as isize);
                }
            }
        }
        crate::main_pin::note_main_window(_frame);
        #[cfg(not(windows))]
        log_display_scale(ctx, _frame);

        // Apply selected theme + contrast only when the relevant
        // settings actually changed (plus once at startup before any
        // user input). The function walks the egui style and replaces
        // colors/strokes — cheap individually but wasted on every
        // vsync frame when nothing has moved. `theme_applied_for`
        // remembers the (theme, contrast, see_through_active, alpha)
        // tuple we last pushed into the context; matching values skip
        // the re-apply entirely.
        {
            puffin::profile_scope!("apply_theme_and_contrast");
            let key = crate::settings::theme_key(&self.settings);
            // The first passes too: the fonts (and the bold faces among them) load on the
            // pass after `set_fonts`, and the control font's faces are measured against them.
            if self.theme_applied_for != Some(key) || ctx.cumulative_pass_nr() < 3 {
                crate::canvas::viewer::simple_bodies::calibrate_control_fonts(ctx);
                crate::settings::apply_theme_and_contrast(ctx, &self.settings);
                self.theme_applied_for = Some(key);
            }
        }

        // Restore persisted always-on-top pin state on the first frame
        // after launch. eframe only honours the runtime WindowLevel
        // command, not a builder hint, so the persisted bool needs to be
        // re-applied here. We piggy-back on `last_fg_exe.is_empty()` —
        // true exactly once at startup — to avoid storing a separate
        // "first frame" flag.
        //
        // Decided here, sent at the end of the pass: nothing fills
        // `last_fg_exe` on Linux (or with auto-switch off), so it repeats
        // every pass there — which is what makes it stick on X11, where the
        // first pass's request reaches a window not mapped yet and is ignored.
        // But each send re-raises us, so it must not go out in the pass that
        // opened a window and released the pin (`main_pin::release`).
        let restore_pin = self.settings.pin_active
            && self.last_fg_exe.is_empty()
            && self.pin_prev_foreground_hwnd.is_none();

        // Read the latest device signals written by the I/O thread (polling rate).
        // `load_full()` returns the current `Arc<HashMap>` — a refcount
        // bump, no map clone. Deref-cloning the map only happens at the
        // few `.last_signals = …` sites that need an owned map.
        {
            puffin::profile_scope!("read_signals_load");
            let snap = self.proc_device_signals.load_full();
            self.last_signals = (*snap).clone();
        }

        // "Ignore capacitive touch in Learn" (device.source toggle): mark the
        // capacitive stick-cap / grip pins of every device that opted in. This is
        // what lets a mapping session finish — a Steam Controller's stick caps and
        // grips otherwise win every Remapper / Touch Zones / Lean "Learn" capture
        // just from the user holding the pad. Only capture reads the mark; the
        // pins stay live for mappings and everything that shows them.
        //
        // Scanned from the ACTIVE tab only: it owns the device pins this frame,
        // matching how `active_tab_device_ids` gates output.
        {
            puffin::profile_scope!("mask_touch_misc");
            let mut suppressed = std::collections::HashSet::new();
            if let Some(tab) = self.tabs.get(self.active_tab) {
                devices_pool::collect_touch_misc_suppressed(&tab.canvas.snarl, &mut suppressed);
            }
            devices_pool::mark_capacitive_learn_mute(&mut self.last_signals, &suppressed);
        }

        // Config overlay (M3): while it's summoned, suppress the physical input
        // devices from the game so the inputs used to navigate/tweak it don't
        // also drive the game. The overlay's own navigation reads the RAW
        // `last_signals` above (unaffected by the engine's internal block), so
        // this never starves nav. Full block first (M3.3) — every physical
        // input device pin present this frame; M3.4 pokes a hole for the pin
        // the focused tweak-pin actually affects. Only take the write lock when
        // the set changes (device hotplug or the overlay opening/closing).
        {
            let want: std::collections::HashSet<(String, String)> =
                if crate::config_overlay::config_overlay_visible(ctx) {
                    // The active tweak-pin asks for the SPECIFIC pins it reads to
                    // PASS THROUGH (M3.4/M3.6) — everything else physical stays
                    // suppressed. Narrowing to those pins (not the whole device)
                    // is what stops e.g. the gyro leaking to the game mouse while
                    // you tweak a stick curve.
                    let passthrough = crate::config_overlay::config_passthrough(ctx);
                    // What the pad is navigating with stays out of the game whatever the
                    // focused pin passes through (see `config_nav_reserved_pins`).
                    let reserved = if crate::config_overlay::config_pad_active(ctx) {
                        self.config_nav_reserved_pins()
                    } else {
                        Vec::new()
                    };
                    // A measure sweep measures the pad's stick and turn IN the game, so
                    // only for it does an unresolvable pin set keep reading the whole pad.
                    let sweep = self.config_active_rws_sweep().is_some();
                    // A blocked stick blocks its WHOLE group. The engine zeroes the names
                    // it is handed, and a patch reads a stick either as its Vec2 or as its
                    // two axes — an SDL pad reports the axes, and `device.source` pairs
                    // them — so a block naming only `right_stick` leaves a mouse mapping
                    // streaming away on `right_stick_y`, and a half-blocked stick reads as
                    // an axis that sticks.
                    let mut want = std::collections::HashSet::new();
                    for (dev, pin) in self.last_signals.keys() {
                        if !config_blocks_pin(
                            passthrough.as_ref(),
                            dev,
                            pin,
                            &reserved,
                            graph::is_physical_input_device(dev),
                            graph::is_physical_pad_id(dev),
                            sweep,
                        ) {
                            continue;
                        }
                        want.insert((dev.clone(), pin.clone()));
                        for sib in stick_group_siblings(pin) {
                            want.insert((dev.clone(), sib.to_string()));
                        }
                    }
                    #[cfg(debug_assertions)]
                    {
                        // Why the pad reaches the game, in one line whenever the answer
                        // changes: the pins the focused tweak-pin asked to pass, how much
                        // nav keeps back, and whether a sweep is reading the pad.
                        let sig = (
                            passthrough.clone().map(|(d, p)| (d, p.join("+"))),
                            reserved.join("+"),
                            sweep,
                        );
                        if self.ui_block_logged != Some(sig.clone()) {
                            self.ui_block_logged = Some(sig);
                            eprintln!(
                                "[ui block] passthrough {:?} reserved {} pin(s) sweep {}",
                                passthrough,
                                reserved.len(),
                                sweep,
                            );
                        }
                    }
                    want
                } else if crate::phase_overlay::visible(ctx) {
                    // The phase tuner takes only what it's driven with: the
                    // game keeps the rest, so motion can be judged while tuning.
                    self.last_signals
                        .keys()
                        .filter(|(dev, pin)| {
                            graph::is_physical_pad_id(dev)
                                && crate::phase_overlay::NAV_PINS.contains(&pin.as_str())
                        })
                        .cloned()
                        .collect()
                } else {
                    std::collections::HashSet::new()
                };
            if want != self.ui_source_block_cache {
                if let Ok(mut g) = self.ui_source_block.write() {
                    *g = want.clone();
                }
                self.ui_source_block_cache = want;
            }
        }

        // Merge live LED/lightbar feedback into the signal map so displays can
        // relay it (the 3D viewer's LED strip). These are sink-bound OUTPUT
        // pins ("lightbar_*"), so they never collide with input pin names. A bar
        // the graph leaves silent falls back to the device-card default, which is
        // the colour the pad is really showing - see `device_led::relay_defaults`.
        //
        // The rest of the bus can't be merged — a virtual pad's sink pins share
        // their names with the source pins it publishes as a device — so the
        // canvas gets its own snapshot instead. Small map (one entry per driven
        // sink pin on the active tab), cloned once per frame.
        let driven: std::collections::HashSet<String> = {
            let bus = self.sink_bus.read().unwrap();
            let mut driven = std::collections::HashSet::new();
            for ((dev, pin), sig) in bus.iter() {
                if pin.starts_with("lightbar_") {
                    driven.insert(dev.clone());
                    self.last_signals.insert((dev.clone(), pin.clone()), *sig);
                }
            }
            self.last_sink_bus.clone_from(&bus);
            driven
        };
        // The device-card default: the colour the pad is actually lit with while
        // the patch drives nothing. The I/O thread sends it straight to the
        // backends, so it never rides the bus just read - which left a pad glowing
        // its swatch's colour drawing a bare grey LED strip. Read once the bus
        // guard is gone, so the two locks are never held at once.
        {
            let defaults = self.led_defaults.read().unwrap();
            for (k, s) in crate::device_led::relay_defaults(&driven, &defaults) {
                self.last_signals.insert(k, s);
            }
        }
        // Refresh device list from I/O thread. Both gilrs and MIDI device
        // listings are populated there, so the UI never contends with the
        // I/O-rate MIDI poll lock (which used to cause MIDI cards to flicker
        // in/out whenever the lock was held during a paint).
        {
            puffin::profile_scope!("read_devices_clone");
            self.devices = self.shared_devices.read().unwrap().clone();
        }
        // Each pad's calibration from the tab in front, as the engine takes it there, for
        // what reads the pad raw: navigation, its cursor and the phase tuner answer the pad
        // as its patch does - sticks deadzoned, triggers pressing at their point, the gyro
        // without its bias.
        {
            puffin::profile_scope!("pad_cals");
            let canvas = &self.tabs[self.active_tab].canvas;
            let dz = self.settings.default_stick_deadzone;
            let pad_cals: HashMap<String, flexinput_engine::eval::PadCalibration> = self
                .devices
                .iter()
                .filter(|d| {
                    !matches!(
                        d.kind,
                        flexinput_devices::ControllerKind::MidiIn
                            | flexinput_devices::ControllerKind::MidiOut
                    )
                })
                .map(|d| {
                    let ty = crate::panels::calibration::device_type_for(
                        &d.id,
                        flexinput_devices::steam_haptics::is_steam_controller(d.vid, d.pid),
                    );
                    (
                        d.id.clone(),
                        crate::panels::calibration::pad_calibration(canvas, &d.id, &ty, dz),
                    )
                })
                .collect();
            if pad_cals != self.pad_cals {
                if let Ok(mut shared) = self.shared_pad_cals.write() {
                    *shared = pad_cals.clone();
                }
                self.pad_cals = pad_cals;
            }
        }
        // Where a Steam Controller's hand-over stands, worked out once a frame: the
        // pacing below reads it, and the warm-up overlay draws its first stage from it.
        let takeover = self.takeover_stage();
        // Gyro warm-up: a pad whose model has a capture gets its thermal
        // state measured once, on connect (the overlay lays it flat), and the
        // engine carries the estimate from there. A pad that disconnects
        // drops its model, so a reconnect measures fresh.
        {
            puffin::profile_scope!("warmup_match");
            // Publish the connect-time measurement's settings, for the
            // Calibration window to say where each pad stands.
            crate::warmup_overlay::set_connect_neutral(
                ctx,
                crate::warmup_overlay::ConnectNeutral {
                    enabled: self.settings.gyro_neutral_on_connect,
                    secs: self.settings.gyro_neutral_secs,
                },
            );
            // Off (Settings ▸ Controllers): no prompt when a pad joins and no
            // calibration from it. A prompt running when the box is unticked
            // is cancelled (its end releases the pad's gyro gate), and pads
            // measured this session give up their live warm-up model — so
            // re-enabling measures them afresh.
            if !self.settings.gyro_neutral_on_connect {
                crate::warmup_overlay::cancel_match(ctx);
                for id in self.warmup_handled.drain() {
                    flexinput_engine::eval::unregister_warmup(&id);
                }
                self.warmup_seen.clear();
            } else {
            /// How long a pad must be here and streaming before its connect-time
            /// measurement may start, so a pad that is merely flickering into the
            /// list is not measured off a half-open handle. Not applied to a pad being
            /// handed over: its prompt starts at once, in its waiting stage.
            const CONNECT_CALM: std::time::Duration = std::time::Duration::from_secs(2);
            self.warmup_seen.retain(|id, _| self.devices.iter().any(|d| &d.id == id));
            for d in self.devices.iter().filter(|d| {
                !matches!(
                    d.kind,
                    flexinput_devices::ControllerKind::MidiIn
                        | flexinput_devices::ControllerKind::MidiOut
                )
            }) {
                if self.warmup_handled.contains(&d.id) {
                    continue;
                }
                // This pad is the one being taken over: the extended prompt, which
                // waits out the replug before asking for it to be laid flat. Starting
                // it here is the point — the pad is still on the desk now, and gone a
                // moment later.
                let handing = self
                    .takeover
                    .as_ref()
                    .is_some_and(|t| Some(t.vid) == d.vid && Some(t.pid) == d.pid);
                if handing {
                    self.warmup_handled.insert(d.id.clone());
                    let ty = crate::panels::calibration::device_type_for(
                        &d.id,
                        flexinput_devices::steam_haptics::is_steam_controller(d.vid, d.pid),
                    );
                    crate::warmup_overlay::request_match(
                        ctx,
                        &self.tabs,
                        self.active_tab,
                        &self.last_signals,
                        &d.id,
                        &ty,
                        true,
                        self.settings.gyro_neutral_secs as f64,
                    );
                    continue;
                }
                if !self
                    .last_signals
                    .contains_key(&(d.id.clone(), "gyro_x".to_string()))
                {
                    continue; // not streaming a gyro yet: try again next frame
                }
                let first = match self.warmup_seen.get(&d.id) {
                    Some(at) => *at,
                    None => {
                        self.warmup_seen.insert(d.id.clone(), std::time::Instant::now());
                        continue; // first frame this pad streamed a gyro
                    }
                };
                if first.elapsed() < CONNECT_CALM {
                    continue;
                }
                self.warmup_handled.insert(d.id.clone());
                let ty = crate::panels::calibration::device_type_for(
                    &d.id,
                    flexinput_devices::steam_haptics::is_steam_controller(d.vid, d.pid),
                );
                crate::warmup_overlay::request_match(
                    ctx,
                    &self.tabs,
                    self.active_tab,
                    &self.last_signals,
                    &d.id,
                    &ty,
                    false,
                    self.settings.gyro_neutral_secs as f64,
                );
            }
            self.warmup_handled.retain(|id| {
                let live = self.devices.iter().any(|d| d.id == *id);
                if !live {
                    flexinput_engine::eval::unregister_warmup(id);
                }
                live
            });
            }
        }
        // The 3D viewer picks a model from the device id, which names no
        // product for an SDL pad (a Steam Controller is `sdl:generic:…`), so
        // it gets the USB ids as well.
        crate::model::note_device_models(
            self.devices
                .iter()
                .filter_map(|d| Some((d.id.as_str(), d.vid?, d.pid?))),
        );
        // A saved Steam Controller node predates its haptic pins and sensor names.
        for device in self
            .devices
            .iter()
            .filter(|d| flexinput_devices::steam_haptics::is_steam_controller(d.vid, d.pid))
        {
            for tab in &mut self.tabs {
                // Read off its own reports the pad names its spare controls
                // itself, so a patch saved against SDL's Misc slots is rewritten
                // to those names first — before the ports below are retitled.
                if crate::canvas::migrate_steam_pad_pins(&mut tab.canvas.snarl, &device.id, false) {
                    tab.canvas.mutation_gen = tab.canvas.mutation_gen.wrapping_add(1);
                }
                if crate::canvas::sync_device_node_pins(&mut tab.canvas.snarl, device) {
                    tab.canvas.mutation_gen = tab.canvas.mutation_gen.wrapping_add(1);
                }
            }
        }

        // Publish the current gamepad skin (VID/PID kind of the connected physical
        // pad, skipping our own virtual outputs; else Xbox) so dynamic `gp:<pin>`
        // icons resolve — and restyle — to whatever controller is in use. Read by
        // `macro_icons::current_gp_skin`.
        {
            let skin = self.current_gamepad_skin();
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("fxi_current_gp_skin"), skin));
        }

        // Publish each pad's calibration (the SAME Arc the engine-side consumers
        // share) so what reads raw device pins — the 3D viewer's "calibrated
        // inputs" option — answers the pads as its patch does. The Arc, not a
        // copy: a `HashMap` in egui's temp data would clone every device's
        // calibration into every frame's read.
        ctx.data_mut(|d| {
            d.insert_temp(
                egui::Id::new("fxi_pad_cals"),
                Arc::clone(&self.shared_pad_cals),
            )
        });

        // Keep HidHide masking in sync with the live patch + device set. Cheap and
        // debounced (only acts when the remapped-physical set actually changes).
        // Eye-button clicks are folded in first, so a click applies this frame;
        // the published state is read by the device cards drawn below.
        self.drain_hidhide_requests();
        self.reconcile_hidhide();
        self.publish_hidhide_ui();
        // A pad whose device node an apply cycled: settled here, a few seconds on,
        // by whether the pad is back to be read.
        self.poll_hidhide_replug();
        self.poll_hidhide_cycled();
        // The light-bar swatch beside the eye: same publish/queue shape.
        self.sync_led_defaults();
        // Raw-pad layouts learned on device nodes: same publish/queue shape.
        self.sync_raw_pad_profiles();

        // Dispatch XInput player-slot requests from the slot circles. Each request
        // is routed to the helper's ordered-reorder engine, which places the named
        // device at the exact clicked slot (displacing peers as needed, with a
        // crash-safe watchdog). The card key identifies the device:
        //   * "output"        — the Easy-mode card → resolve the active virtual id,
        //   * "virtual.*"      — a Virtual Xbox sink node (key IS its device_id),
        //   * "gilrs:xinput:*" — a physical Xbox source node (key IS its device_id;
        //                        we look up its VID/PID so the helper can find the
        //                        physical XUSB devnode).
        // Runs off the UI thread (blocking, multi-second helper IPC).
        #[cfg(windows)]
        for (card, slot) in crate::easy::io_panel::drain_xinput_slot_requests() {
            // Resolve (device_id, vid, pid) for the request.
            let resolved: Option<(String, Option<u16>, Option<u16>)> =
                if card == crate::easy::io_panel::XINPUT_CARD_OUTPUT {
                    self.active_virtual_xinput_device_id()
                        .map(|id| (id, None, None))
                // NOT `jc2:` — a Joy-Con 2 has no XInput presence at all
                // (Windows binds no driver to it), so there is no slot to
                // assign and the HIDMaestro lookup would find nothing.
                } else if card.starts_with("gilrs:") || card.starts_with("sdl:") {
                    // Physical source — find its VID/PID from the live device list.
                    let vp = self
                        .devices
                        .iter()
                        .find(|d| d.id == card)
                        .map(|d| (d.vid, d.pid))
                        .unwrap_or((None, None));
                    Some((card.clone(), vp.0, vp.1))
                } else {
                    // Virtual sink node — the card key is the device_id itself.
                    Some((card.clone(), None, None))
                };
            match resolved {
                Some((dev_id, vid, pid)) => {
                    // Optimistically record the assignment so the "this device's
                    // slot" glow is correct immediately (and stays correct with
                    // multiple XInput devices present, which we can't otherwise
                    // correlate). The engine places the device at this slot.
                    crate::easy::io_panel::record_xinput_slot_assignment(&dev_id, slot);
                    std::thread::spawn(move || {
                        match flexinput_hidmaestro::helper::assign_xinput_slot(
                            &dev_id, vid, pid, slot,
                        ) {
                            Ok(()) => eprintln!("[xinput-slot] assigned {dev_id} to slot {slot}"),
                            Err(e) => {
                                eprintln!("[xinput-slot] assign {dev_id} → slot {slot} failed: {e}")
                            }
                        }
                    });
                }
                None => eprintln!("[xinput-slot] no XInput device resolved for card '{card}'"),
            }
        }

        // Gamepad UI navigation: consume the active nav device's input and
        // drive FlexInput's own UI. Must run after `last_signals` is refreshed
        // (above) and before the Easy panel renders so selection/edit changes
        // show this frame. Also publishes the `ui_nav_suppress` flag.
        {
            puffin::profile_scope!("gamepad_nav");
            // Nav reads and edits what the layers on screen show, and an edit of it goes to
            // the layer, as with the mouse.
            let tab = self.active_tab;
            let shown = crate::layers::show_all_layer_values(ctx, &mut self.tabs[tab].canvas.snarl);
            self.run_gamepad_nav(ctx);
            if let Some(t) = self.tabs.get_mut(tab) {
                crate::layers::hide_all_layer_values(ctx, &mut t.canvas.snarl, shown);
            }
        }

        // Desktop Settings window shortcut-chord capture: when a learn is in
        // flight but the gamepad settings panel is NOT open, the capture was
        // started from the real Settings window (mouse). Pump it from any
        // connected gamepad so the user can still press a controller combo
        // there. The gamepad-panel path captures inside nav_drive_gp_settings.
        // Held off while the mappings preview is up: the pad is previewing, and
        // a random press must not land in a Learn that is open behind it.
        if self.gamepad_nav.chord_learn.is_some()
            && !self.gamepad_nav.settings_open
            && !crate::mapping_overlay::overlay_visible(ctx)
        {
            self.drive_chord_learn_desktop();
        }

        // When nav-only is OFF, the background shortcut watcher fires the combos
        // globally (even while a game is focused) — no in-app scan needed here.
        // When nav-only is ON, the focus-gated path inside run_gamepad_nav
        // (driving device only) owns them; the watcher only handles config.

        // Publish the set of `midi_in:N` / `midi_out:N` IDs referenced by
        // canvas device.source / device.sink nodes (across all tabs and
        // sub-patch editors). The MIDI watch thread reads this to decide
        // which OS handles to keep open vs release: unpinned handles are
        // closed so loopMIDI can actually remove ports the user deletes.
        {
            puffin::profile_scope!("rebuild_pinned_midi");
            let mut pinned: HashSet<String> = HashSet::new();
            for tab in &self.tabs {
                for (_, n) in tab.canvas.snarl.nodes_ids_data() {
                    if n.value.module_id == "device.source" || n.value.module_id == "device.sink" {
                        if let Some(id) = n.value.params.get("device_id").and_then(|v| v.as_str()) {
                            if id.starts_with("midi_in:") || id.starts_with("midi_out:") {
                                pinned.insert(id.to_string());
                            }
                        }
                    }
                }
            }
            for ed in &self.sub_patch_editors {
                for (_, n) in ed.canvas.snarl.nodes_ids_data() {
                    if n.value.module_id == "device.source" || n.value.module_id == "device.sink" {
                        if let Some(id) = n.value.params.get("device_id").and_then(|v| v.as_str()) {
                            if id.starts_with("midi_in:") || id.starts_with("midi_out:") {
                                pinned.insert(id.to_string());
                            }
                        }
                    }
                }
            }
            *self.pinned_midi_ids.write().unwrap() = pinned;
        }

        // Publish the MIDI In ports for this frame's mapping cards: learning a
        // MIDI output needs the PORTS, and an idle port publishes no pins to
        // find it by.
        {
            let ports: Vec<(String, String)> = self
                .devices
                .iter()
                .filter(|d| d.kind == flexinput_devices::ControllerKind::MidiIn)
                .map(|d| (d.id.clone(), d.display_name.clone()))
                .collect();
            crate::canvas::viewer::set_midi_in_registry(ctx, ports);
        }

        // The loop guard, for the MIDI Out badge and the Settings MIDI section —
        // and any unmute asked for last frame. Never waits on the lock: the
        // backend is busy on its own thread, and a frame without a fresh view
        // keeps the last one.
        {
            let unmutes = crate::canvas::viewer::take_midi_unmutes(ctx);
            let flushes = crate::canvas::viewer::take_midi_flushes(ctx);
            if let Ok(mut g) = self.midi_backend.try_lock() {
                if let Some(midi) = g.as_mut() {
                    for id in &unmutes {
                        midi.reset_breaker(id);
                    }
                    for id in &flushes {
                        midi.flush_input(id);
                    }
                    let (pairs, muted) = midi.guard_status();
                    crate::canvas::viewer::set_midi_guard_view(
                        ctx,
                        crate::canvas::viewer::MidiGuardView {
                            pairs: pairs
                                .into_iter()
                                .map(|p| (p.out_id, p.in_id, p.status))
                                .collect(),
                            muted,
                        },
                    );
                }
            } else if !unmutes.is_empty() {
                // Busy this frame: ask again next frame rather than dropping it.
                for id in &unmutes {
                    crate::canvas::viewer::request_midi_unmute(ctx, id);
                }
                for id in &flushes {
                    crate::canvas::viewer::request_midi_flush(ctx, id);
                }
            }
        }

        // Feed learned MIDI pins into the active tab's MIDI In nodes.
        {
            let snarl = &mut self.tabs[self.active_tab].canvas.snarl;
            if let Ok(mut midi_g) = self.midi_backend.try_lock() {
                if let Some(midi) = midi_g.as_mut() {
                    let learning: Vec<(NodeId, String)> = snarl
                        .nodes_ids_data()
                        .filter(|(_, n)| {
                            n.value.module_id == "device.source"
                                && n.value.params.get("learning").and_then(|v| v.as_bool())
                                    == Some(true)
                                && n.value
                                    .params
                                    .get("device_id")
                                    .and_then(|v| v.as_str())
                                    .map(|id| id.starts_with("midi_in:"))
                                    .unwrap_or(false)
                        })
                        .map(|(id, n)| {
                            let dev_id = n.value.params["device_id"]
                                .as_str()
                                .unwrap_or("")
                                .to_string();
                            (id, dev_id)
                        })
                        .collect();

                    for (node_id, device_id) in learning {
                        if let Some(pin) = midi.take_learned_pin(&device_id) {
                            if let Some(node) = snarl.get_node_mut(node_id) {
                                crate::canvas::viewer::add_midi_output_pin(node, &pin);
                            }
                        }
                    }
                }
            } // close if let Some(midi) + if let Ok(midi_g)
        }

        self.engine.tick();

        // Update foreground tracking for auto-switch (auto-bypass is gated on auto_switch too).
        if self.auto_switch {
            if let Some(fg_exe) = crate::process_list::foreground_exe() {
                if fg_exe != self.last_fg_exe {
                    self.last_fg_exe = fg_exe.clone();
                }
                if let Some(idx) = self.tabs.iter().position(|t| {
                    t.bound_exes
                        .iter()
                        .any(|b| b.eq_ignore_ascii_case(&self.last_fg_exe))
                }) {
                    self.set_active_tab(idx);
                }
            }
        }

        // Track the most recent external (non-FlexInput) foreground HWND
        // so the pin flip-flop has a target when the user toggles via the
        // in-app button (at which point FlexInput is foreground and a
        // fresh `foreground_hwnd()` call returns None). Cheap on Windows
        // — one user32 call per frame. Skipped while the pin is engaged
        // because FlexInput sits on top and any "external" window the
        // user clicks would itself be a flip target we don't want to
        // overwrite.
        if !self.settings.pin_active {
            if let Some(hwnd) = crate::process_list::foreground_hwnd() {
                self.pin_last_external_hwnd = Some(hwnd);
            }
        }

        #[cfg(not(windows))]
        self.raise_focused_hotkeys(ctx);
        // Consume any global-hotkey toggle requests from the hook thread BEFORE
        // computing effective_bypass, so the visible tab-dot flips this frame.
        if self.panic_toggle_requested.swap(false, Ordering::Relaxed) {
            self.panic_active = !self.panic_active;
        }
        // The overlays' monitor, picked in the header: kept.
        if let Some(choice) = crate::monitors::take_changed() {
            self.settings.overlay_monitor = choice;
            self.settings_dirty = true;
        }
        // See-through chord (background watcher) flips the same state the eye
        // toggle drives; write the data slot too so the canvas frame agrees.
        if self
            .seethrough_toggle_requested
            .swap(false, Ordering::Relaxed)
        {
            let next = !self.settings.see_through_active;
            self.settings.see_through_active = next;
            self.settings_dirty = true;
            ctx.data_mut(|d| {
                d.insert_temp(egui::Id::new(crate::canvas::SEE_THROUGH_DATA_KEY), next)
            });
        }

        // ── See-through: mirror the eye-toggle data slot into settings ────
        // The zoom-overlay button writes the new state into a temp data
        // slot (so it doesn't need a mutable reference to settings); we
        // pull that here. Writing back the slot every frame is harmless —
        // it's a `Cell`-style store, not a queue.
        {
            let key = egui::Id::new(crate::canvas::SEE_THROUGH_DATA_KEY);
            let from_slot: bool = ctx
                .data(|d| d.get_temp::<bool>(key))
                .unwrap_or(self.settings.see_through_active);
            if from_slot != self.settings.see_through_active {
                self.settings.see_through_active = from_slot;
                self.settings_dirty = true;
            }
        }

        // Overlay visibility persists the same way (titlebar ▣ / hotkey /
        // chord all write the ctx slot; we mirror it into settings here).
        {
            let from_slot = crate::overlay::overlay_visible(ctx);
            if from_slot != self.settings.overlay_visible {
                self.settings.overlay_visible = from_slot;
                self.settings_dirty = true;
            }
        }
        // Config overlay visibility persists the same way (M3).
        {
            let from_slot = crate::config_overlay::config_overlay_visible(ctx);
            if from_slot != self.settings.config_overlay_visible {
                self.settings.config_overlay_visible = from_slot;
                self.settings_dirty = true;
            }
        }

        // ── Pin / always-on-top toggle ────────────────────────────────────
        // The keyboard listener thread AND the Guide-button watcher share
        // the same `pin_toggle_requested` flag — we consume it once per
        // frame and re-apply the WindowLevel command so the change takes
        // effect immediately. We also handle the optional focus flip-flop
        // (capture HWND on pin-on, restore on pin-off) here, on the UI
        // thread, where the Win32 calls are safe to make.
        // A window the pin would cover opened (a file dialog, a sub-patch
        // editor, a link's browser): `main_pin::release` already took us out
        // of the topmost band; settle the setting, and winit's level where it
        // keeps one. Before the toggle, so a pin pressed while a dialog was up
        // still lands.
        if let Some(owed) = crate::main_pin::take_released() {
            self.unpin_quietly(ctx, owed == crate::main_pin::Released::TellWinit);
        }
        if self.pin_toggle_requested.swap(false, Ordering::Relaxed) {
            self.toggle_pin(ctx);
        }
        crate::main_pin::publish(self.settings.pin_active);

        // ── Overlay visibility toggle (global hotkey) ─────────────────────
        // The keyboard listener thread raises the flag; flip the ctx slot
        // here on the UI thread (show_overlay reads it later this frame).
        if self.overlay_toggle_requested.swap(false, Ordering::Relaxed) {
            crate::overlay::set_overlay_visible(ctx, !crate::overlay::overlay_visible(ctx));
        }

        // ── Config overlay visibility toggle (global hotkey, M3) ──────────
        if self
            .config_overlay_toggle_requested
            .swap(false, Ordering::Relaxed)
        {
            let on = crate::config_overlay::config_overlay_visible(ctx);
            crate::config_overlay::set_config_overlay_visible(ctx, !on);
        }
        // ── Previous / next patch tab (gamepad shortcut) ───────────────────
        if self.tab_prev_requested.swap(false, Ordering::Relaxed) && self.active_tab > 0 {
            self.set_active_tab(self.active_tab - 1);
        }
        if self.tab_next_requested.swap(false, Ordering::Relaxed)
            && self.active_tab + 1 < self.tabs.len()
        {
            self.set_active_tab(self.active_tab + 1);
        }
        // ── Phase tuner over the game (gamepad shortcut) ──────────────────
        if self
            .phase_overlay_toggle_requested
            .swap(false, Ordering::Relaxed)
        {
            let on = crate::phase_overlay::visible(ctx);
            if on {
                // Closed by its shortcut mid-adjustment: keep what it was set to.
                self.settings_dirty = true;
            }
            crate::phase_overlay::set_visible(ctx, !on);
        }
        // ── Mappings visualiser over the pad (gamepad shortcut) ───────────────
        if self
            .mappings_toggle_requested
            .swap(false, Ordering::Relaxed)
        {
            let on = crate::mapping_overlay::overlay_visible(ctx);
            crate::mapping_overlay::set_overlay_visible(ctx, !on);
        }
        // Escape closes it, from the global hotkey: the preview's viewport is
        // click-through and a game holds the focus, so the key never reaches a
        // window. The chord is only registered while there is something to close.
        crate::mapping_overlay::sync_esc_hotkey(ctx, &self.mappings_esc_shortcut);
        if self
            .mappings_esc_requested
            .swap(false, Ordering::Relaxed)
            && crate::mapping_overlay::overlay_visible(ctx)
        {
            crate::mapping_overlay::set_overlay_visible(ctx, false);
        }

        // ── Info overlay EDIT-mode toggle (global hotkey) ─────────────────
        // Flip the overlay's edit-mode slot; entering edit also makes the
        // overlay visible (you can't arrange pins you can't see).
        if self
            .edit_overlay_toggle_requested
            .swap(false, Ordering::Relaxed)
        {
            let editing = crate::overlay::overlay_edit(ctx);
            if !editing {
                crate::overlay::set_overlay_visible(ctx, true);
            }
            crate::overlay::set_overlay_edit(ctx, !editing);
        }

        // Republish the shortcut chords to the background watcher so it stays in
        // sync however a binding changed (Settings row OR gamepad chord-capture
        // OR the nav-only toggle). Only writes when something differs — bindings
        // change rarely, so this is a cheap compare most frames.
        {
            let mut want = chord_watch_config_from(&self.settings);
            // The patch's own Home / Capture chords: let through to it.
            want.patch_chords = patch_leader_chords(&self.tabs[self.active_tab].canvas);
            let stale = self
                .config_chord_cfg
                .read()
                .map(|c| *c != want)
                .unwrap_or(true);
            if stale {
                if let Ok(mut c) = self.config_chord_cfg.write() {
                    *c = want;
                }
            }
        }
        // Publish the set of pads currently selected for UI navigation (nav mode
        // on) so the watcher can restrict nav-only shortcuts to them, even while
        // a game is focused. Read-only view of the per-device nav flags.
        {
            // A nav switch clicked on a device node in the canvas (Advanced mode
            // has no device card to carry it) arrives here, where the nav map is.
            for (id, on) in crate::gamepad_nav::drain_nav_toggles() {
                self.gamepad_nav.mode.insert(id, on);
            }
            let nav_default = self.settings.gamepad_ui_nav_default;
            let own_virtual = self.own_virtual_device_ids();
            let candidates: HashSet<String> = self
                .devices
                .iter()
                .filter(|d| {
                    !matches!(
                        d.kind,
                        flexinput_devices::ControllerKind::MidiIn
                            | flexinput_devices::ControllerKind::MidiOut
                    )
                })
                .map(|d| d.id.clone())
                .collect();
            let want: HashSet<String> = self
                .devices
                .iter()
                .filter(|d| candidates.contains(&d.id))
                .filter(|d| !own_virtual.contains(&d.id))
                .filter(|d| {
                    self.gamepad_nav
                        .mode
                        .get(&d.id)
                        .copied()
                        .unwrap_or(nav_default)
                })
                .map(|d| d.id.clone())
                .collect();
            // Read back by the device node header, which draws the same switch.
            // Published here — ahead of the central panel — so a click and the
            // state it shows are never a frame apart.
            crate::gamepad_nav::publish_nav_state(&want, &own_virtual, &candidates);
            let stale = self
                .nav_enabled_devices
                .read()
                .map(|s| *s != want)
                .unwrap_or(true);
            if stale {
                if let Ok(mut s) = self.nav_enabled_devices.write() {
                    *s = want;
                }
            }
        }

        // Deferred pin-off foreground handoff. Scheduled by `toggle_pin` on
        // pin-off as `(target, delay_frames)`. eframe processes the
        // `WindowLevel::Normal` command in winit ~1 frame after we issue it,
        // and that re-activates us — so if we yielded foreground inline the
        // target app would blink forward then FlexInput would snap back. We
        // instead wait out the delay (requesting repaints so idle frames
        // still tick) and do the handoff ONCE, after the level change has
        // settled. Doing it once avoids spamming the synthetic ALT keystroke
        // `bring_hwnd_to_front` uses to defeat focus-stealing prevention.
        if let Some((hwnd, delay)) = self.pin_pending_yield {
            if delay > 0 {
                self.pin_pending_yield = Some((hwnd, delay - 1));
                ctx.request_repaint();
            } else {
                if hwnd != 0 {
                    let _ = crate::process_list::bring_hwnd_to_front(hwnd);
                } else if let Some(me) = self.self_hwnd {
                    crate::process_list::yield_foreground_below(me);
                }
                self.pin_pending_yield = None;
            }
        }

        // Effective bypass: manual toggle OR (auto mode on AND auto-bypass AND bound process not in focus).
        // Panic mode forces bypass on the active tab so its bypass indicator
        // flips green→orange the moment the shortcut fires.
        let active_idx = self.active_tab;
        let panic_active_now = self.panic_active;
        // Neutral means neutral: 3DOF orientations and steering wheels start over, both
        // as panic is engaged and as it is released - by its shortcut or its button.
        if panic_active_now != self.panic_was_active {
            self.panic_was_active = panic_active_now;
            flexinput_engine::reset_gyro_modules();
        }
        let effective_bypass: Vec<bool> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, tab)| {
                let auto = self.auto_switch
                    && tab.auto_bypass
                    && !tab.bound_exes.is_empty()
                    && !tab
                        .bound_exes
                        .iter()
                        .any(|b| b.eq_ignore_ascii_case(&self.last_fg_exe));
                let panic = panic_active_now && i == active_idx;
                tab.bypassed || auto || panic
            })
            .collect();

        let canvas_has_nodes = self.tabs[self.active_tab]
            .canvas
            .snarl
            .nodes_ids_data()
            .next()
            .is_some();

        // Push a fresh graph snapshot to the processing thread each frame.
        {
            puffin::profile_scope!("build_and_publish_graph");
            // Which curves a motion sensor feeds — read by the graph builder
            // (they run on the whole sensor) and by the curve bodies (units).
            crate::canvas::viewer::refresh_motion_units(
                &mut self.tabs[self.active_tab].canvas.snarl,
            );
            // Two copies of one preset carry the same layer ids: the second gets
            // its own, its cards with it (only ever right after a paste or load).
            {
                let canvas = &mut self.tabs[self.active_tab].canvas;
                if crate::layers::give_layers_own_ids(&canvas.layers, &mut canvas.snarl) {
                    canvas.mutation_gen = canvas.mutation_gen.wrapping_add(1);
                }
                // Every card an id of its own: layers name cards by it.
                canvas.give_cards_ids();
                // Keep Layer Activators' rows and pins in step with their level's layers.
                canvas.sync_layer_activators();
            }
            let (graph_snap, dirty_uids) = {
                puffin::profile_scope!("build_processing_graph");
                let defaults = self.nav_device_defaults();
                let canvas = &self.tabs[self.active_tab].canvas;
                let (mut graph, dirty) = build_processing_graph(&canvas.snarl, defaults);
                // The layers, for the engine to switch while the patch runs. The
                // one being edited is in the graph already.
                let armed = canvas.armed_layer().map(|(_, id)| id);
                graph.layers = crate::layers::engine_table(&canvas.layers, &canvas.snarl, armed);
                (graph, dirty)
            };
            {
                puffin::profile_scope!("write_proc_graph");
                // ArcSwap publish: proc thread reads via `load()` which
                // is lock-free and only refcount-bumps the Arc handle.
                //
                // Only if something changed, which is almost never. A new
                // snapshot makes the engine work out its caches again and free
                // the old one, on its high-priority thread: at one tick per poll
                // that added 25-70% to every tick.
                if **self.proc_graph.load() != graph_snap {
                    self.proc_graph.store(std::sync::Arc::new(graph_snap));
                }
            }
            if !dirty_uids.is_empty() {
                let snarl = &mut self.tabs[self.active_tab].canvas.snarl;
                for (id, node_ref) in snarl.nodes_ids_data_mut() {
                    if dirty_uids.contains(&id.0) {
                        node_ref.value.extra.aux_f32_dirty = false;
                    }
                }
            }
        }

        // Pull outputs from the processing thread: pre-populate eval_cache, sync display state.
        //
        // `try_lock` instead of `lock` — the proc thread holds the same
        // mutex while writing each catchup batch; if we'd block here a
        // slow paint frame snowballs into mutex-stall amplification.
        // Skipping the drain costs one frame of display staleness
        // (≤16 ms, imperceptible) and the data arrives on the next
        // frame instead.
        //
        // IMPORTANT: this profile_scope! is inside an explicit block.
        // A bare `profile_scope!(...)` at function-body scope binds the
        // RAII guard to function exit, so the "pull_outputs_and_display"
        // timing would include canvas_show and everything else below
        // — a misleading number we had to debug once already.
        {
            puffin::profile_scope!("pull_outputs_and_display");
            self.eval_cache.clear();
            if canvas_has_nodes {
                let drained = {
                    puffin::profile_scope!("drain_proc_outputs");
                    match self.proc_outputs.try_lock() {
                        Ok(mut out) => {
                            for (&(uid, pin), &sig) in &out.node_outputs {
                                self.eval_cache.insert((NodeId(uid), pin), sig);
                            }
                            let last = std::mem::take(&mut out.last_inputs);
                            let last_out = std::mem::take(&mut out.last_outputs);
                            let scopes = std::mem::take(&mut out.scope_pending);
                            let gyro_cal = std::mem::take(&mut out.gyro_cal_requests);
                            Some((last, last_out, scopes, gyro_cal))
                        }
                        Err(_) => None,
                    }
                };
                if let Some((last_inputs_snap, last_outputs_snap, scope_batch, gyro_cal)) = drained
                {
                    // Calibrate Gyro presses from mapping cards: the prompt runs
                    // here, beside the other overlays.
                    crate::gyro_cal_overlay::request(ctx, &self.last_signals, gyro_cal);
                    let scope_count = scope_batch.len();
                    let li_count = last_inputs_snap.len();
                    let lo_count = last_outputs_snap.len();
                    puffin::profile_scope!(
                        "display_state_sizes",
                        format!("scope={} li={} lo={}", scope_count, li_count, lo_count)
                    );
                    let mut scope_lookup: HashMap<usize, Vec<Vec<Option<f32>>>> = {
                        puffin::profile_scope!("scope_lookup_build");
                        let mut m: HashMap<usize, Vec<Vec<Option<f32>>>> = HashMap::new();
                        for (uid, sample) in scope_batch {
                            m.entry(uid).or_default().push(sample);
                        }
                        m
                    };
                    {
                        puffin::profile_scope!("apply_display_state");
                        apply_display_state(
                            &mut self.tabs[self.active_tab].canvas.snarl,
                            None,
                            &last_inputs_snap,
                            &last_outputs_snap,
                            &mut scope_lookup,
                        );
                    }
                }
            }
        } // end pull_outputs_and_display scope

        // Signal routing and device flushing are handled by the I/O thread.
        // panic_active is already folded into effective_bypass above so the
        // tab-bar indicator and the I/O thread stay in sync from the same source.
        //
        // The mappings preview asks for the same suppression on its own terms:
        // pressing buttons while the wiring is on screen must not reach the game.
        // It is NOT a tab bypass - the patch still runs, so the cards fire and the
        // layers the preview is explaining really switch; only the outgoing virtual
        // device state is reset each tick (see `route_virtual_devices`). That is why
        // this rides the I/O flag and not `effective_bypass`, which also drives the
        // tab's bypass indicator and would read as "my patch is off".
        self.io_bypass.store(
            effective_bypass[self.active_tab] || crate::mapping_overlay::overlay_visible(ctx),
            Ordering::Relaxed,
        );

        // ── Main window ───────────────────────────────────────────────────────
        // Build live device IDs for the canvas status dots.
        let live_device_ids: std::collections::HashSet<String> = {
            let active_ids: std::collections::HashSet<String> =
                self.active_tab_device_ids.read().unwrap().clone();
            let virtual_live: Vec<String> = {
                let devs = self.shared_virtual_devices.lock().unwrap();
                devs.iter()
                    .filter(|d| d.is_connected() && active_ids.contains(d.id()))
                    .map(|d| d.id().to_string())
                    .collect()
            };
            self.devices
                .iter()
                .map(|d| d.id.clone())
                .chain(virtual_live)
                .collect()
        };

        // Which card (and side) a picker session is editing, for its body to
        // mark on whichever surface it's drawn. Every pass, ahead of the
        // window freeze below: a main window kept from drawing must still take
        // the mark down once the picker closes. A session whose card was
        // deleted or moved under it ends first.
        self.keep_picker_card_edit_on_its_card();
        self.publish_picker_card_edit(ctx);

        let root_facts =
            window_facts(ctx, egui::ViewportId::ROOT).without_hover(ctx, egui::ViewportId::ROOT);
        // A press keeps it drawing through to the pass that sees the release.
        if ctx.input(|i| i.pointer.any_down()) {
            self.wake_passes = self.wake_passes.max(WAKE_PASSES - 1);
        }
        let root_may_freeze = !self.windows_must_draw(ctx) && self.wake_passes == 0;
        self.wake_passes = self.wake_passes.saturating_sub(1);
        let root_freeze_unfocused = self.freeze_unfocused_windows();
        let root_step =
            self.main_window_freeze
                .step(&root_facts, root_may_freeze, root_freeze_unfocused);
        self.root_kept_last_pass = root_step == WindowStep::KeepFrame;
        if root_step == WindowStep::KeepFrame {
            eframe::egui_wgpu::keep_frame_on_screen(egui::ViewportId::ROOT);
            // The one thing in the drawing that isn't for the eyes.
            self.persist_window_geometry(ctx);
            if self.settings_dirty {
                settings::save_settings(&self.settings);
                self.settings_dirty = false;
            }
        } else {
            puffin::profile_scope!("draw_main_window");
            if self
                .draw_main_window(ctx, &effective_bypass, &live_device_ids)
                .is_break()
            {
                return;
            }
        }

        // ── Sub-patch editor windows ──────────────────────────────────────────
        {
            puffin::profile_scope!("show_subpatch_editors");
            show_subpatch_editors(self, ctx, &live_device_ids);
        }
        // A link clicked this pass opens the browser once the pass ends, which
        // a pinned main window would cover.
        if ctx.output(|o| {
            o.commands
                .iter()
                .any(|c| matches!(c, egui::OutputCommand::OpenUrl(_)))
        }) {
            crate::main_pin::release();
        }
        // The startup pin restore decided at the top of the pass, unless the
        // pass unpinned (toggle, Alt+Tab, or a window opened).
        if restore_pin && crate::main_pin::pinned() && self.settings.pin_active {
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::AlwaysOnTop,
            ));
            // Plasma on Wayland ignores the level; KWin pins it instead, once.
            #[cfg(target_os = "linux")]
            {
                static RESTORED: AtomicBool = AtomicBool::new(false);
                if !RESTORED.swap(true, Ordering::Relaxed) {
                    crate::kwin::pin_main_window(true);
                }
            }
        }

        // ── Info overlay ──────────────────────────────────────────────────────
        // Transparent click-through viewport; paces its own repaint, so it
        // stays smooth even when the bg-throttle branch below asks for a
        // slower cadence (egui keeps the earliest requested deadline).
        {
            puffin::profile_scope!("show_overlay");
            crate::overlay::show_overlay(self, ctx);
        }

        // ── Mappings preview ────────────────────────────────────────────
        // The pad's live wiring over the game: its 3D model, and a chip on each
        // remapped input joined to it by a line. A transparent click-through
        // viewport like the info overlay's, so the game stays under the mouse; the
        // pad's output is held from the game while it is up (see `io_bypass`).
        // A chip click arrives as a request: pick it up and walk it, one step
        // A chip click in the mappings preview asks the editor to open where
        // that mapping lives: pick the request up and walk it, one step per
        // frame (each step's sub-patch editor appears the frame after it is
        // asked for).
        if let Some(req) = ctx.data_mut(|d| {
            d.remove_temp::<(
                usize,
                Vec<usize>,
                &'static str,
                Option<String>,
                Option<String>,
                bool,
            )>(crate::mapping_overlay::jump_id())
        }) {
            self.jump_nav = Some(JumpNav {
                tab: req.0,
                path: req.1,
                stage: 0,
                scope: req.2,
                cid: req.3,
                dest: req.4,
                curve: req.5,
                from_easy: false,
                began: std::time::Instant::now(),
            });
        }
        self.step_jump(ctx);
        {
            puffin::profile_scope!("show_mapping_overlay");
            crate::mapping_overlay::show(self, ctx);
        }

        // ── Virtual Menu overlay ──────────────────────────────────────────────
        // A SECOND transparent viewport, summoned by open menus (eval-side
        // truth) or a menu's position-edit mode; fully independent of the info
        // overlay's visibility.
        {
            puffin::profile_scope!("show_menu_overlay");
            crate::menu_overlay::show_menu_overlay(self, ctx);
        }

        // ── Calibrate Gyro prompt ─────────────────────────────────────────────
        // Another transparent viewport, up only while a card's Calibrate Gyro
        // press is running: asks for the pad to be laid down, calibrates its
        // gyro once still, tunes its spike filter, and fades out.
        {
            puffin::profile_scope!("show_gyro_cal_overlay");
            let fps = self.overlay_fps();
            crate::gyro_cal_overlay::show(
                ctx,
                &mut self.tabs,
                self.active_tab,
                &self.last_signals,
                &self.spike_filter_settings,
                fps,
            );
        }
        // Gyro warm-up: the guided capture, and the connect-time measurement
        // of a pad whose model has one.
        {
            puffin::profile_scope!("show_warmup_overlay");
            let fps = self.overlay_fps();
            crate::warmup_overlay::show(
                ctx,
                &mut self.tabs,
                self.active_tab,
                &self.last_signals,
                &self.spike_filter_settings,
                fps,
                takeover,
            );
        }
        // ── Real World Calibration ────────────────────────────────────────────
        // RWS Aim's calibration widgets on the config overlay (pinned from the module's
        // body), and the big prompts of a calibration running over the game.
        {
            puffin::profile_scope!("rws_cal");
            crate::rws_cal::sync(ctx, &mut self.tabs, self.active_tab);
            let fps = self.overlay_fps();
            crate::rws_cal::show(ctx, &mut self.tabs, self.active_tab, fps);
        }
        {
            puffin::profile_scope!("show_phase_overlay");
            let fps = self.overlay_fps();
            crate::phase_overlay::show(
                ctx,
                &mut self.settings,
                &mut self.settings_dirty,
                &self.last_signals,
                &self.pad_cals,
                fps,
            );
        }

        // ── Config overlay ────────────────────────────────────────────────────
        // A THIRD transparent viewport (M3): shortcut-summoned, interactive over
        // its panel + click-through elsewhere, for live parameter tweaking.
        {
            puffin::profile_scope!("show_config_overlay");
            crate::config_overlay::show_config_overlay(self, ctx);
        }
        // A mouse "Special…" click on a pinned Remapper body inside the config
        // overlay emitted a picker request during the pass above; drain it here
        // (before the main-window drain grabs it next frame with no viewport) and
        // route it to the picker's own over-the-game viewport.
        if crate::config_overlay::config_overlay_visible(ctx) {
            if let Some(req) = crate::canvas::viewer::take_special_picker_request(ctx) {
                self.open_special_picker(req, Some(crate::config_overlay::picker_viewport_id()));
            }
            if let Some(req) = crate::canvas::viewer::take_midi_modal_request(ctx) {
                self.open_midi_modal(req, Some(crate::config_overlay::picker_viewport_id()));
            }
        }

        // Repaint scheduling:
        //   Focused → vsync (or 100 ms fallback for empty patch). The user
        //       is actively using the app; smoothness wins. Animated
        //       widgets (scopes, glow) can request vsync freely — they
        //       go through request_repaint_throttled() but suppression
        //       is off when focused so the request lands.
        //   Background → user's chosen bg_repaint_hz (clamped 1..30).
        //       REPAINT_SUPPRESSED is true above, so widget-internal
        //       repaints are short-circuited, and the only request that
        //       lands is this one, which dictates the rate.
        let has_virtual = !self.active_tab_device_ids.read().unwrap().is_empty();
        let bg_hz = self
            .settings
            .bg_repaint_hz
            .clamp(settings::BG_REPAINT_HZ_MIN, settings::BG_REPAINT_HZ_MAX);
        let bg_interval_ms = 1000_u64 / bg_hz as u64;
        if bg_throttle {
            ctx.request_repaint_after(std::time::Duration::from_millis(bg_interval_ms));
        } else if canvas_has_nodes || has_virtual {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        // Sanity log when the setting changes — eyeballing whether the
        // slider is actually wired through. Throttle to one print per change.
        #[cfg(debug_assertions)]
        {
            if self.last_logged_repaint_hz != Some(bg_hz) {
                eprintln!(
                    "[settings] bg_repaint_hz = {} (interval = {} ms)",
                    bg_hz, bg_interval_ms
                );
                self.last_logged_repaint_hz = Some(bg_hz);
            }
        }

        // ── Transient notices ─────────────────────────────────────────
        // Self-expiring, so nothing here needs dismissing. Frames are asked for
        // while one is up: a notice that outlived the last repaint would sit there
        // until the user moved something.
        self.notices.retain(|(_, at)| at.elapsed() < NOTICE_LIFETIME);
        if !self.notices.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            draw_notices(ctx, &self.notices);
        }

        // ── Gamepad-nav overlays: cursor ─────────────────────────────────
        let root_drawn = root_step != WindowStep::KeepFrame;
        if root_drawn {
            self.draw_nav_cursor(ctx);
        }
        // Where the cursor is, for graphs that read their value under it —
        // in the config overlay's viewport while that is up (it draws the
        // same cursor there), else the main window's.
        {
            let key = egui::Id::new(crate::canvas::viewer::NAV_CURSOR_KEY);
            if self.gamepad_nav.cursor_visible {
                let vp = if crate::config_overlay::config_overlay_visible(ctx) {
                    egui::ViewportId::from_hash_of("fxi_config_overlay")
                } else {
                    egui::ViewportId::ROOT
                };
                let pos = self.gamepad_nav.cursor_pos;
                ctx.data_mut(|d| d.insert_temp(key, (vp, pos)));
            } else {
                ctx.data_mut(|d| d.remove_temp::<(egui::ViewportId, egui::Pos2)>(key));
            }
        }

        // ── Inner edge shadow ────────────────────────────────────────────
        // A pronounced gradient darkening at all four window edges,
        // fading to transparent toward the center. Grounds the
        // window's dimensions — especially useful in see-through mode
        // where the minimalist surfaces can blur into the desktop, but
        // it's a subtle depth cue in opaque mode too. Painted on a
        // foreground layer UNDER the 1px border so the border still
        // reads as the crisp outer edge.
        if root_drawn {
            paint_inner_window_shadow(ctx);
        }

        // ── Window border ────────────────────────────────────────────────
        // We turned off OS decorations (`with_decorations(false)`) so
        // paint a 1 px subtle border ourselves. Skipped while
        // maximized so the window snaps cleanly to monitor edges.
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if root_drawn && !maximized {
            let rect = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("app_window_border"),
            ));
            // Inset by half a pixel so the 1px stroke sits inside the
            // window bounds and isn't cropped by the corner region.
            let border_rect = rect.shrink(0.5);
            let stroke_color = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 40);
            painter.rect_stroke(
                border_rect,
                egui::CornerRadius::ZERO,
                egui::Stroke::new(1.0_f32, stroke_color),
                egui::StrokeKind::Inside,
            );
        }

        if root_drawn {
            handle_window_resize(ctx);
        }
        if root_step == WindowStep::DrawDimmed {
            paint_window_veil(ctx);
            // A pass egui throws away never reaches the screen, and the rerun
            // shouldn't take the veil as already there.
            if ctx.will_discard() {
                self.main_window_freeze.forget_veil();
            }
        }

        // ── Reconcile shared virtual-device pool against canvas state ────
        // Cheap; catches sink-node adds/removes that happened anywhere
        // this frame (panel "+", panel "X", canvas drop, right-click
        // delete, undo/redo, paste). Runs once per frame at the end so
        // every edit path converges on a consistent pool. Both reconcile and
        // prune enqueue work on the device-ops worker — never blocking IPC on
        // the UI thread. `pending_device_ids` keeps the per-frame reconcile from
        // re-enqueueing a create that's still in flight; prune only fires for
        // devices actually present in the pool, so it can't double-send either.
        //
        // Prune goes FIRST, deliberately. Switching a pad to its USB audio
        // variant (or back) re-points one node, so the old pad is unreferenced
        // and the new id is needed in the same frame; the worker takes its queue
        // in order, so tearing down before building keeps the two from being
        // plugged in over each other. A persona attaching while the pad it
        // replaces is still live was how an Edge switch ended with neither.
        {
            let needed: Vec<String> = self
                .tabs
                .iter()
                .flat_map(|t| snarl_virtual_device_ids(&t.canvas.snarl))
                .collect();
            // A failed id whose node was removed should be retryable on re-add:
            // drop it from the failed set once it's no longer referenced.
            self.failed_device_ids
                .retain(|id| needed.iter().any(|n| n == id));
            prune_devices_async(
                &self.shared_virtual_devices,
                &mut self.pending_device_ids,
                &self.device_ops.tx,
                &self.tabs,
            );
            reconcile_shared_devices(
                &self.shared_virtual_devices,
                &mut self.pending_device_ids,
                &self.failed_device_ids,
                &self.device_ops.tx,
                &needed,
            );
        }
        // Refresh the I/O thread's active-tab device id filter.
        self.refresh_active_tab_device_ids();

        // Crash-recovery autosave. Runs last, after every edit path has
        // converged for the frame, and no-ops unless a settled edit changed
        // persistent state since the previous write (see the method docs).
        self.maybe_write_recovery_snapshot();

        self.ui_passes.end_pass(pass_start, root_drawn, vp_focused);
    }

    /// Called by eframe just before the application exits. Persist workspace
    /// (if opted in) and settings here.
    fn on_exit(&mut self) {
        settings::save_settings(&self.settings);
        self.save_workspace_now();
        // Clean exit — discard the crash-recovery snapshot so the next launch
        // starts fresh. It only survives an *abnormal* exit (GPU-loss relaunch
        // or hard crash), which is exactly when we want to restore from it.
        settings::delete_recovery();

        // "Keep virtual controllers alive": before the device pool is dropped,
        // tell each device to relinquish its OS node so Drop won't tear it down.
        // Without this, HidMaestroDevice::drop unconditionally calls
        // helper::destroy on a clean exit — removing the very nodes the persist
        // setting promises to keep for reclaim next launch. The helper's own
        // parent-death/exit teardown already respects persist; this closes the
        // app-side Drop path that bypassed it.
        #[cfg(windows)]
        if self.settings.persist_virtual_devices {
            if let Ok(mut pool) = self.shared_virtual_devices.lock() {
                for dev in pool.iter_mut() {
                    dev.persist_on_drop();
                }
            }
        }
    }

    /// Override of the default eframe clear color (which is a 70%-opaque
    /// dark gray — meant to look reasonable in non-transparent mode and to
    /// give a hint of the desktop in transparent mode). For our see-through
    /// toggle to actually go fully transparent we have to clear to RGBA 0;
    /// otherwise that opaque-by-default gray sits behind the canvas's
    /// alpha-faded `bg_frame` and you get a "more gray" effect at low alpha
    /// instead of full transparency.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.settings.see_through_active {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            // Mirror the eframe default — dark gray, ~70% alpha — so the
            // non-transparent mode looks identical to before.
            egui::Color32::from_rgba_unmultiplied(12, 12, 12, 180).to_normalized_gamma_f32()
        }
    }
}

/// What kind of gamepad interaction the selected sub-patch widget supports.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NavWidgetKind {
    /// Not interactable (label, graph, svg, …).
    None,
    /// Knob / constant — South enters value-edit, dpad/stick adjusts.
    Value,
    /// Dropdown — South enters, dpad/stick cycles options.
    Dropdown,
    /// Switch — South toggles directly (no edit mode).
    Toggle,
    /// Response curve — RT adds a dot, LT deletes a dot (direct, no edit mode).
    Curve,
    /// Remapper / Map Action — LT/RT cycle the mapping filter (direct).
    Remapper,
    /// Multi-control row — South enters; left/right pick a field; up/down/stick
    /// edit it. Covers gyro rows, curve option rows, counter min/max, etc. Also
    /// used for single-field generic widgets (one field).
    MultiField,
    /// Touch Zones pad (the pinned "field" element) — South enters line editing
    /// (`TzLines`): cycle/grab/move/recenter dividers, add/remove in mapping mode.
    TouchZones,
    /// Touch Zones mapping CARDS widget — South enters the zone-tab + Learn/
    /// Assign/Add flow (`TzCards`).
    TouchZoneCards,
}

/// Identifies a setting in the gamepad-native settings panel for get/set.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GpSettingKey {
    PollingHz,
    OutputHz,
    OutputSync,
    OutputSyncPerFrame,
    OutputSyncPhase,
    OutputSyncFollowVrr,
    SampleRateHz,
    SampleRateMode,
    BgRepaintHz,
    FreezeBackground,
    NavDefault,
    CursorMaxSpeed,
    CursorAccel,
    Contrast,
    KeepWorkspace,
    CollapseNodes,
    ShowVirtuals,
    DefDeadzone,
    DefGyroMult,
    DefMouseSens,
    ChordsNavOnly,
    HomeExclusive,
    GrayTint,
    ControlFontMono,
    ControlFontBold,
    ControlFontSize,
}

/// Stepping model for a generic numeric nav param.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum NavStep {
    /// Decade-quantized (ms / sample counts): step size grows by powers of ten
    /// with the value's magnitude. <10 → 1 (fine 0.1); 10–100 → 5 (fine 1);
    /// 100–1000 → 50 (fine 10); etc.
    Decade,
    /// Plain proportional (0..1-style params like phase): fraction of the value.
    Linear,
    /// Explicit per-press step magnitude (coarse); fine = ×0.1. For params whose
    /// BOUNDS are far wider than the useful editing granularity (e.g. a response
    /// curve's in/out min-max are ±100 to allow extremes but are tuned near ±1),
    /// where `Linear`'s span-proportional step is uselessly huge.
    Fixed(f32),
    /// `Fixed` in a DISPLAY unit, for a param shown scaled (display = param ×
    /// `factor`): stepping, grid snap and the HUD readout all work in display
    /// units, and the result is written back in param units. E.g. RWS Mouse
    /// Scale, stored per degree but shown per 360°.
    FixedScaled { coarse: f32, factor: f32 },
}

/// Numeric-edit descriptor for a generic nav-editable widget element.
#[derive(Clone, Copy)]
pub(crate) struct NavParamSpec {
    key: &'static str,
    lo: f32,
    hi: f32,
    default: f32,
    step: NavStep,
}

/// One editable field inside a (possibly multi-control) widget element. Pinned
/// rows often bundle several controls (gyro steering opts, curve range, counter
/// min/max, invert checkboxes, …). The nav editor focuses one field at a time
/// (left/right between fields) and edits it (up/down or stick). `label` shows in
/// the focus HUD.
#[derive(Clone)]
pub(crate) enum NavField {
    Value {
        key: &'static str,
        lo: f32,
        hi: f32,
        default: f32,
        step: NavStep,
    },
    Enum {
        key: &'static str,
        opts: &'static [&'static str],
    },
    Toggle {
        key: &'static str,
    },
    /// Writes two params at once from a chosen option (label, value_a, value_b)
    /// — for the gyro mode rows that set family+axis together.
    EnumPair {
        key_a: &'static str,
        key_b: &'static str,
        opts: &'static [(&'static str, &'static str, &'static str)],
    },
    /// A JSM Config setting, named at runtime because the fields come from the
    /// config TEXT rather than from a fixed table of params — which is also why
    /// it carries a name instead of a `&'static str` key: there is no param to
    /// write, and editing goes back through the same text rewrite a drag uses.
    JsmValue {
        name: String,
    },
    /// JSM Config's "Calibrate RWC" row. It edits nothing by itself — South
    /// opens the panel, which then owns the pad (`nav_drive_jsm_calibrate`) the
    /// way the command list does. It is a field only so the pad can FOCUS it,
    /// and so its rect lines up with the one the tune panel publishes.
    JsmCalibrate,
}

#[derive(Clone)]
pub(crate) struct NavFieldDef {
    /// Borrowed for the fixed tables; owned for fields discovered at runtime.
    pub(crate) label: std::borrow::Cow<'static, str>,
    pub(crate) field: NavField,
}

/// How a gamepad-settings row is edited.
pub(crate) enum GpSettingKind {
    Toggle {
        key: GpSettingKey,
    },
    IntSlider {
        lo: f32,
        hi: f32,
        step: f32,
        key: GpSettingKey,
    },
    FloatSlider {
        lo: f32,
        hi: f32,
        step: f32,
        key: GpSettingKey,
    },
    /// Steps through a fixed list of (value, label) pairs, stopping at the
    /// ends. The underlying value is stored as `f32` (matching IntSlider) but
    /// the display string comes from the label. Used where only some values
    /// are valid or a slider doesn't make sense (the polling and output rates).
    Cycle {
        key: GpSettingKey,
        opts: &'static [(f32, &'static str)],
    },
    /// Gamepad shortcut chord: South closes the panel and starts a chord
    /// capture for `target` (so the user can press the combo with the panel
    /// out of the way). Displays the currently-assigned combo.
    ChordLearn {
        target: crate::gamepad_nav::ChordTarget,
    },
}

/// Log the windowing system and the display scale the compositor reports for
/// the main window, once and again whenever the scale changes (a Wayland
/// fractional scale can arrive after the first frame). A UI that looks
/// unscaled is either the compositor reporting 1.0 or the app running under
/// XWayland; this tells which. Printed to stderr (a terminal launch shows it).
#[cfg(not(windows))]
fn log_display_scale(ctx: &egui::Context, frame: &eframe::Frame) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::sync::atomic::AtomicU32;
    static LOGGED_BITS: AtomicU32 = AtomicU32::new(0);
    let Some(scale) = ctx.input(|i| i.viewport().native_pixels_per_point) else {
        return;
    };
    if LOGGED_BITS.swap(scale.to_bits(), Ordering::Relaxed) == scale.to_bits() {
        return;
    }
    let backend = match frame.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Wayland(_)) => "Wayland",
        Ok(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)) => "X11",
        Ok(_) => "other",
        Err(_) => "unknown",
    };
    eprintln!("FlexInput display: {backend}, scale {scale}");
}

/// One row in the gamepad-native settings panel.
pub(crate) struct GpSettingRow {
    label: String,
    kind: GpSettingKind,
    suffix: &'static str,
}

impl FlexInputApp {
    /// The hotkey listener threads are Windows-only (RegisterHotKey). Elsewhere
    /// the same chords work while FlexInput has keyboard focus: raise the flags
    /// those threads would. Not while a chord is being recorded, which would
    /// otherwise toggle on the very press that sets it.
    #[cfg(not(windows))]
    fn raise_focused_hotkeys(&self, ctx: &egui::Context) {
        use crate::pin_hotkey::chord_pressed;
        if self.panic_learning
            || self.pin_learning
            || self.overlay_learning
            || self.config_overlay_learning
            || self.edit_overlay_learning
        {
            return;
        }
        let p = &self.panic_shortcut;
        let s = &self.settings;
        ctx.input(|i| {
            let pin =
                |c: &PinShortcut| chord_pressed(i, c.ctrl, c.shift, c.alt, c.win, c.key.as_deref());
            for (hit, flag) in [
                (
                    chord_pressed(i, p.ctrl, p.shift, p.alt, p.win, p.key.as_deref()),
                    &self.panic_toggle_requested,
                ),
                (pin(&s.pin_shortcut), &self.pin_toggle_requested),
                (pin(&s.overlay_shortcut), &self.overlay_toggle_requested),
                (
                    pin(&s.config_overlay_shortcut),
                    &self.config_overlay_toggle_requested,
                ),
                (
                    pin(&s.edit_overlay_shortcut),
                    &self.edit_overlay_toggle_requested,
                ),
            ] {
                if hit {
                    flag.store(true, Ordering::Relaxed);
                }
            }
            // Escape closes the mappings preview. It is not a settings chord:
            // on Windows the hotkey thread grabs it system-wide while the
            // preview is up; here it works while FlexInput has focus.
            if crate::mapping_overlay::overlay_visible(ctx)
                && chord_pressed(i, false, false, false, false, Some("Escape"))
            {
                self.mappings_esc_requested.store(true, Ordering::Relaxed);
            }
        });
    }

    /// Persist the main window's position/size/maximized state into settings so
    /// the next launch restores it (see `main.rs` + `startup_window_geometry`).
    /// Called each frame; only marks `settings_dirty` on a real change.
    ///
    /// While maximized, the stored pos/size are LEFT at the last restored-down
    /// geometry (so un-maximizing returns there) and only the flag is updated.
    /// Position/size are captured only when the pointer is up, so an in-progress
    /// custom-chrome move/resize (which drags with the button held) records just
    /// the final settled rect rather than every intermediate frame.
    fn persist_window_geometry(&mut self, ctx: &egui::Context) {
        let (outer, inner, maximized, minimized) = ctx.input(|i| {
            let vp = i.viewport();
            (vp.outer_rect, vp.inner_rect, vp.maximized, vp.minimized)
        });
        if minimized == Some(true) {
            return;
        }
        let is_max = maximized == Some(true);
        if is_max != self.settings.window_maximized {
            self.settings.window_maximized = is_max;
            self.settings_dirty = true;
        }
        if is_max {
            return; // preserve the restored-down geometry while maximized
        }
        if ctx.input(|i| i.pointer.any_down()) {
            return; // wait for the move/resize to settle
        }
        let pos_rect = outer.or(inner);
        let size_rect = inner.or(outer);
        if let (Some(pr), Some(sr)) = (pos_rect, size_rect) {
            // egui reports these in ZOOMED points; scale back to 100% units so
            // the startup window (created before the UI scale applies) restores
            // at the same physical size and place.
            let z = ctx.zoom_factor();
            let pos = [pr.min.x * z, pr.min.y * z];
            let size = [sr.width() * z, sr.height() * z];
            if size[0] < 100.0 || size[1] < 100.0 {
                return; // ignore degenerate/transient sizes
            }
            let pos_changed = self.settings.window_pos.map_or(true, |p| {
                (p[0] - pos[0]).abs() > 1.0 || (p[1] - pos[1]).abs() > 1.0
            });
            let size_changed = self.settings.window_size.map_or(true, |s| {
                (s[0] - size[0]).abs() > 1.0 || (s[1] - size[1]).abs() > 1.0
            });
            if pos_changed || size_changed {
                self.settings.window_pos = Some(pos);
                self.settings.window_size = Some(size);
                self.settings_dirty = true;
            }
        }
    }

    /// Per-frame gamepad UI-navigation driver. Reads the active nav device's
    /// signals, drives FlexInput's own UI (selection / edit / tabs / menus /
    /// cursor / Alt+Tab), and publishes the output-suppression flag.
    ///
    /// Runs only in Easy mode. Output suppression is gated on FlexInput holding
    /// window focus, so alt-tabbing to a game restores normal mappings.
    fn run_gamepad_nav(&mut self, ctx: &egui::Context) {
        use crate::gamepad_nav as gn;

        // Publish the pass every nav highlight is stamped with this frame, so a
        // pinned body / glow painter can gate against it from ANY viewport — the
        // config overlay renders in its own viewport whose `cumulative_pass_nr`
        // differs from the root's, which is why highlights kept mismatching over
        // the game. Read via `crate::widgets::nav_pass`. (Compute the pass BEFORE
        // taking the data lock — nesting the two ctx locks self-deadlocks.)
        let nav_pass_now = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(crate::widgets::NAV_PASS_KEY), nav_pass_now));

        let raw_focused = ctx.input(|i| i.focused);
        let easy_mode = self.settings.ui_mode == settings::UiMode::Easy;
        let nav_default = self.settings.gamepad_ui_nav_default;
        // The config overlay (M3) can be summoned in any UI mode, and its own
        // viewport (not the root) holds focus while the user drives it — so it
        // enables nav regardless of easy-mode / root focus.
        let config_visible = crate::config_overlay::config_overlay_visible(ctx);
        {
            let view = if config_visible {
                crate::canvas::viewer::config_overlay_viewport()
            } else {
                egui::ViewportId::ROOT
            };
            ctx.data_mut(|d| d.insert_temp(egui::Id::new(crate::widgets::NAV_VIEW_KEY), view));
        }
        // Closing the overlay mid-edit must not leave the shared nav state
        // (edit_level + the config override) pointed at a config pin — that would
        // hijack the main sub-patch nav. Reset on close.
        if !config_visible && self.gamepad_nav.config_nav_sel.is_some() {
            self.gamepad_nav.config_nav_sel = None;
            self.gamepad_nav.edit_level = crate::gamepad_nav::EditLevel::Widget;
        }

        // The driver also runs when the app is pinned on-top (Windows may report
        // it unfocused even though it's visible and the user is driving it) and
        // while the Alt+Tab switcher is engaged (OS Alt+Tab steals focus the
        // moment Alt presses, but we must keep holding Alt until Select is
        // released).
        //
        // NOTE: see-through is a purely visual backdrop-alpha effect — it does
        // NOT make the window click-through at the Win32 level (no
        // WS_EX_TRANSPARENT is ever applied). An earlier gate disabled nav
        // whenever pin + see-through were both on, treating see-through as a
        // pass-through intent that was never implemented. That left the window
        // pinned, on top, and visible but with nav dead. Removed.
        let focused = raw_focused
            || self.settings.pin_active
            || self.gamepad_nav.alt_tab_active
            || config_visible;
        // While the mappings preview is up, the pad is previewing, not driving:
        // presses under it must not move the selection or edit the settings
        // behind it. The chord that raises and lowers it lives in the
        // background watcher, and Escape is a global hotkey, so closing stays
        // live whatever nav does.
        let focused = focused && !crate::mapping_overlay::overlay_visible(ctx);

        // ALL nav-enabled physical gamepads drive the UI at once, merged into one
        // `NavInput` (see `merge_nav_input`): a split Joy-Con pair is one
        // controller to the user, so a held North on the right half must survive
        // the left half's d-pad, and a face press must not be eaten as a
        // "device switch" frame. Edge detection runs on the merged set, so it is
        // continuous whichever pad a button lives on.
        //
        // `active_dev` is still ONE pad — the last to show fresh activity (a
        // press, or a stick/trigger past the deadzone; gyro is EXCLUDED since
        // it's effectively always active) — but only for what can't be merged:
        // the legend's glyph skin and the gyro cursor. Devices excluded: MIDI,
        // and FlexInput's own loopback virtuals (feedback loop).
        let mut active_dev: Option<String> = None;
        let mut active_input: Option<gn::NavInput> = None;
        let mut nav_devs: Vec<String> = Vec::new();
        if focused && (easy_mode || config_visible) {
            // FlexInput's own loopback virtuals — excluded from nav to avoid a
            // feedback loop driving the UI from our own output.
            let nav_excluded_ids = self.own_virtual_device_ids();
            // Eligible = nav-enabled, non-MIDI, not our own virtual loopback.
            let eligible: Vec<String> = self
                .devices
                .iter()
                .filter(|d| {
                    !matches!(
                        d.kind,
                        flexinput_devices::ControllerKind::MidiIn
                            | flexinput_devices::ControllerKind::MidiOut
                    )
                })
                .filter(|d| !nav_excluded_ids.contains(&d.id))
                .filter(|d| {
                    *self
                        .gamepad_nav
                        .mode
                        .entry(d.id.clone())
                        .or_insert(nav_default)
                })
                .map(|d| d.id.clone())
                .collect();

            const STICK_DZ: f32 = 0.35;
            // Buttons a gamepad shortcut is using never reach nav: the D-pad
            // of a Home+D-pad chord must not also step the selection.
            let shortcut_owned = self
                .shortcut_owned
                .read()
                .map(|s| s.clone())
                .unwrap_or_default();
            let prev_pressed = &self.gamepad_nav.prev_pressed;
            // Each pad through its calibration (`pad_cals`), its triggers stepped against
            // their points frame to frame.
            let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.1);
            let stock = flexinput_engine::eval::PadCalibration::default();
            let trig_cross = &mut self.gamepad_nav.trig_cross;
            trig_cross.retain(|id, _| eligible.contains(id));
            let inputs: Vec<(String, gn::NavInput)> = eligible
                .iter()
                .map(|id| {
                    let cal = self.pad_cals.get(id).unwrap_or(&stock);
                    let triggers = trig_cross.entry(id.clone()).or_default();
                    let mut nav = gn::read_nav_input_calibrated(
                        &self.last_signals,
                        id,
                        prev_pressed,
                        cal,
                        triggers,
                        dt,
                    );
                    gn::mask_owned(&mut nav, id, &shortcut_owned);
                    (id.clone(), nav)
                })
                .collect();

            // The pad that shows fresh activity becomes `active_dev`. A press
            // outranks movement, and a still-moving sticky pad keeps the role
            // over another pad's movement, so a drifting stick can't steal it.
            let moved = |nav: &gn::NavInput| {
                nav.lstick.length() > STICK_DZ
                    || nav.rstick.length() > STICK_DZ
                    || nav.lt_down
                    || nav.rt_down
            };
            let sticky = self
                .gamepad_nav
                .active_dev
                .as_ref()
                .filter(|d| eligible.contains(d));
            let sticky_moving = sticky
                .and_then(|d| inputs.iter().find(|(id, _)| id == d))
                .is_some_and(|(_, nav)| moved(nav));
            let newly_active = inputs
                .iter()
                .find(|(_, nav)| !nav.rising.is_empty())
                .or_else(|| {
                    if sticky_moving {
                        None
                    } else {
                        inputs.iter().find(|(_, nav)| moved(nav))
                    }
                })
                .map(|(id, _)| id.clone());

            // Resolve the active pad: a newly-active one wins; else keep the
            // sticky pad if still eligible; else seed from the tab's source or
            // the first eligible pad.
            let chosen = newly_active.or_else(|| sticky.cloned()).or_else(|| {
                // Seed: the active tab's source device if it's eligible…
                let src = self.tabs[self.active_tab]
                    .canvas
                    .snarl
                    .nodes_ids_data()
                    .find(|(_, n)| n.value.module_id == "device.source")
                    .and_then(|(_, n)| {
                        n.value
                            .params
                            .get("device_id")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string())
                    });
                match src {
                    Some(s) if eligible.contains(&s) => Some(s),
                    _ => eligible.first().cloned(),
                }
            });

            if let Some(dev) = chosen {
                // Start from the active pad (its gyro is the one kept), then
                // fold every other nav pad in.
                let mut nav = inputs
                    .iter()
                    .find(|(id, _)| *id == dev)
                    .map(|(_, n)| n.clone())
                    .expect("active nav pad is one of the eligible pads");
                for (id, other) in &inputs {
                    if *id != dev {
                        gn::merge_nav_input(&mut nav, other);
                    }
                }
                active_dev = Some(dev);
                active_input = Some(nav);
            }
            nav_devs = eligible;
        }

        // Suppress mapped output while focused + nav-enabled so the controller
        // drives only the UI.
        let any_nav_enabled = active_dev.is_some();
        // The config overlay suppresses input SELECTIVELY via its own engine
        // source-block (blocking every physical device EXCEPT the tweak-pin's
        // passthrough). The global `ui_nav_suppress`/`io_bypass` gate would drop
        // ALL output — including the passthrough — so it must stay off while the
        // overlay owns nav.
        self.ui_nav_suppress
            .store(any_nav_enabled && !config_visible, Ordering::Relaxed);
        if active_dev.is_some() {
            let pass = ctx.cumulative_pass_nr();
            ctx.data_mut(|data| {
                // Every nav pad, not just the active one: each is driving the
                // UI, so a Learn on any of them must wait for its arm handshake.
                for dev in &nav_devs {
                    data.insert_temp(egui::Id::new(("gp_nav_active", dev.clone())), pass);
                }
                // Global flag: nav owns the sub-patch selection this frame, so
                // the body renderer must NOT clear `selected_item` (it normally
                // wipes selection every frame when not in layout-edit mode).
                data.insert_temp(egui::Id::new("gp_nav_owns_selection"), pass);
            });
        }

        let (dev_id, mut nav) = match (active_dev, active_input) {
            (Some(d), Some(n)) => (d, n),
            _ => {
                // No active device this frame. Still age out the cursor and
                // release a stuck Alt if the switcher was somehow left on.
                if self.gamepad_nav.alt_tab_active && !focused {
                    self.alt_tab_release();
                }
                if self.gamepad_nav.cursor_visible
                    && self.gamepad_nav.cursor_last_move.elapsed().as_secs_f32() > 3.0
                {
                    self.gamepad_nav.cursor_visible = false;
                }
                // No nav-enabled device at all → clear stale edge state.
                self.gamepad_nav.prev_pressed.clear();
                self.gamepad_nav.active_dev = None;
                // Nav isn't driving: every shortcut has its buttons back.
                self.publish_nav_claims(&[]);
                return;
            }
        };
        self.publish_nav_claims(&nav_devs);
        // A button in a chord of the patch's layer cards (Y + touchpad click) acts on
        // release, and not when the chord came down: that press was the card's.
        {
            let chords = crate::layers::switch_chords(&self.tabs[self.active_tab].canvas);
            if !chords.is_empty() {
                let signals = &self.last_signals;
                let devs = &nav_devs;
                let held = |chord: &[String]| {
                    devs.iter().any(|d| {
                        chord.iter().all(|p| {
                            signals
                                .get(&(d.clone(), p.clone()))
                                .is_some_and(|s| s.as_bool())
                        })
                    })
                };
                self.gamepad_nav.chord_defer.apply(&mut nav, &chords, held);
            }
        }
        // When nav STARTS (no pad drove it last frame), suppress this frame's
        // rising edges so buttons already held — e.g. the press that focused the
        // window — don't fire an action; the user must release+repress to act.
        // A change of active pad is NOT such a frame: input is merged across
        // pads, so the edge state is continuous (clearing there made every
        // press on the other half of a Joy-Con pair cost two presses).
        if self.gamepad_nav.active_dev.is_none() {
            nav.rising.clear();
            self.gamepad_nav.prev_pressed = nav.pressed.clone();
        }
        // Record the active nav pad so the bottom legend bar can render with
        // the right button-glyph skin this frame.
        self.gamepad_nav.active_dev = Some(dev_id.clone());

        // Who has the layout: the mouse (a trackpad, a finger) once it's used here, until the
        // pad picks or moves something again - its highlights fade meanwhile, its cursor
        // hides and the Easy body stops following its selection (`widgets::pointer_owns`).
        // A press, a scroll or a touch takes it at once; a move only once the pad has been
        // left alone a moment, as a cursor nudged by something else - a game, a pad's mouse
        // output - moves too.
        let pad_idle = self
            .gamepad_nav
            .last_pad_input
            .is_none_or(|t| t.elapsed().as_secs_f32() > 0.6);
        if crate::widgets::pointer_pressed(ctx) || (pad_idle && crate::widgets::pointer_moved(ctx))
        {
            crate::widgets::note_pointer_activity(ctx);
            self.gamepad_nav.cursor_visible = false;
        }
        let pad_used = !nav.rising.is_empty()
            || nav.lstick.length() > 0.5
            || nav.rstick.length() > 0.3
            || (nav.rt_down && !self.gamepad_nav.prev_rt)
            || (nav.lt_down && !self.gamepad_nav.prev_lt);
        if pad_used {
            crate::widgets::note_pad_activity(ctx);
            self.gamepad_nav.last_pad_input = Some(std::time::Instant::now());
        }

        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.1);

        // Shortcut-chord toggles are handled entirely by the background watcher
        // (nav-only restricts them to the nav-selected pads via the published
        // device set), so there's no in-driver evaluation here anymore.

        // ── Alt+Tab window switcher (Select held) ───────────────────────────
        // While engaged, the controller is dedicated to the switcher.
        if self.gamepad_nav.alt_tab_active {
            self.drive_alt_tab(&dev_id, &nav);
            self.gamepad_nav.prev_pressed = nav.pressed.clone();
            ctx.request_repaint();
            return;
        }

        // ── Live mapping capture (Learn armed): hold nav inert ──────────────
        // While a mapping body is capturing a chord from this pad (Remapper / Map
        // Action / 3DOF-to-2D Lean Learn, Touch Zones 🎮), the demonstrated
        // buttons must reach the capture and NOTHING else — this sits above every
        // global handler so LB/RB can't flip tabs, Select can't Alt-Tab, Start
        // can't open the preset list, LS/RS can't undo/redo mid-capture. (The
        // per-widget inert checks only covered the widget's own handlers, which
        // run after all of those.) Checked after the Alt-Tab driver so a held
        // Select still releases Alt.
        if crate::widgets::nav_held_for_capture(ctx) {
            self.nav_hold_for_capture(ctx, &nav, config_visible);
            return;
        }

        // ── Select / minus → Alt+Tab window switcher (hold to keep switching) ─
        // Engaged immediately on press; holds Alt while Select is held, releases
        // (commits) on release. No File menu — egui menus can't be gamepad-
        // navigated, so Select is dedicated to the OS switcher — except while a
        // widget that takes Select for itself is being edited (`nav_claimed_buttons`),
        // where the press goes to that widget instead.
        if nav.is_rising("btn_back") && !self.nav_widget_claims("btn_back") {
            self.enter_alt_tab(&dev_id, ctx);
            self.gamepad_nav.prev_pressed = nav.pressed.clone();
            ctx.request_repaint();
            return;
        }

        // ── Config overlay (M3.5): owns nav while summoned ───────────────────
        // Takes precedence over sub-patch / left-panel / settings nav so the pad
        // drives the overlay's tweak-pins. (Select→Alt-Tab above still works.)
        if config_visible {
            self.nav_drive_config_overlay(ctx, &nav, dt);
            self.gamepad_nav.prev_pressed = nav.pressed.clone();
            self.gamepad_nav.prev_lt = nav.lt_down;
            self.gamepad_nav.prev_rt = nav.rt_down;
            ctx.request_repaint();
            return;
        }

        // ── Start: tap = preset dropdown, hold (>250ms) = gamepad Settings ───
        // Stands aside, like Select above, for a widget being edited that takes
        // Start for itself. A press already in progress is dropped rather than
        // left to fire on release.
        if self.nav_widget_claims("btn_start") {
            self.gamepad_nav.start_down_at = None;
        } else if nav.is_rising("btn_start") {
            self.gamepad_nav.start_down_at = Some(std::time::Instant::now());
            self.gamepad_nav.start_hold_fired = false;
        }
        if nav.pressed.contains("btn_start") {
            if let Some(t) = self.gamepad_nav.start_down_at {
                if !self.gamepad_nav.start_hold_fired && t.elapsed().as_millis() >= 250 {
                    // Open the gamepad-native settings panel (the real Settings
                    // window can't be gamepad-navigated). Toggle so a second
                    // hold closes it.
                    self.gamepad_nav.settings_open = !self.gamepad_nav.settings_open;
                    if self.gamepad_nav.settings_open {
                        self.gamepad_nav.settings_index = 0;
                        self.gamepad_nav.settings_editing = false;
                    }
                    self.gamepad_nav.start_hold_fired = true;
                }
            }
        } else if let Some(t) = self.gamepad_nav.start_down_at.take() {
            // Released before the hold threshold → tap → toggle preset dropdown.
            if t.elapsed().as_millis() < 250 && !self.gamepad_nav.start_hold_fired {
                self.gamepad_nav.preset_nav_open = !self.gamepad_nav.preset_nav_open;
            }
        }

        // ── Gamepad settings panel (modal: captures dpad/South/East/West) ────
        if self.gamepad_nav.settings_open {
            let rt_rising = nav.rt_down && !self.gamepad_nav.prev_rt;
            let lt_rising = nav.lt_down && !self.gamepad_nav.prev_lt;
            self.nav_drive_gp_settings(&nav, rt_rising, lt_rising);
            self.gamepad_nav.prev_pressed = nav.pressed.clone();
            self.gamepad_nav.prev_rt = nav.rt_down;
            self.gamepad_nav.prev_lt = nav.lt_down;
            ctx.request_repaint();
            return;
        }

        // ── Virtual KB/M picker (modal: captures dpad/LS/South/North/East) ────
        if self.gamepad_nav.kbm_picker_open {
            let step = self.picker_step(&nav, dt);
            self.drive_kbm_picker(ctx, step, &nav);
            self.gamepad_nav.prev_pressed = nav.pressed.clone();
            ctx.request_repaint();
            return;
        }

        // ── Press-mode picker (modal: up/down move, South apply, East cancel) ─
        if self.gamepad_nav.press_mode_open {
            let mut step_dir: Option<gn::NavDir> = None;
            if nav.is_rising("dpad_up") {
                step_dir = Some(gn::NavDir::Up);
            } else if nav.is_rising("dpad_down") {
                step_dir = Some(gn::NavDir::Down);
            }
            if step_dir.is_none() {
                if let Some(d) = gn::stick_dir(nav.lstick) {
                    if matches!(d, gn::NavDir::Up | gn::NavDir::Down)
                        && self.gamepad_nav.repeat_dir != Some(d)
                    {
                        self.gamepad_nav.repeat_dir = Some(d);
                        step_dir = Some(d);
                    } else if !matches!(d, gn::NavDir::Up | gn::NavDir::Down) {
                        self.gamepad_nav.repeat_dir = None;
                    }
                } else {
                    self.gamepad_nav.repeat_dir = None;
                }
            }
            self.drive_press_mode_picker(step_dir, &nav);
            self.gamepad_nav.prev_pressed = nav.pressed.clone();
            ctx.request_repaint();
            return;
        }

        // ── MIDI editor window (modal: rows, values, South add, East close) ──
        if self.gamepad_nav.midi_modal.is_some() {
            let step_dir = self.picker_step_dir(&nav, dt);
            self.drive_midi_modal(ctx, step_dir, &nav);
            self.gamepad_nav.prev_pressed = nav.pressed.clone();
            ctx.request_repaint();
            return;
        }

        // ── Preset dropdown navigation (modal: captures dpad/South/East) ──────
        // When open, the controller drives the preset list (rendered + applied
        // by the Easy center panel, which owns the preset index/apply logic).
        if self.gamepad_nav.preset_nav_open {
            self.gamepad_nav.preset_nav_step = 0;
            if nav.is_rising("dpad_up") {
                self.gamepad_nav.preset_nav_step = -1;
            }
            if nav.is_rising("dpad_down") {
                self.gamepad_nav.preset_nav_step = 1;
            }
            if let Some(d) = gn::stick_dir(nav.lstick) {
                // Discrete step per fresh deflection (no auto-repeat for a list).
                if self.gamepad_nav.repeat_dir != Some(d) {
                    self.gamepad_nav.repeat_dir = Some(d);
                    match d {
                        gn::NavDir::Up => self.gamepad_nav.preset_nav_step = -1,
                        gn::NavDir::Down => self.gamepad_nav.preset_nav_step = 1,
                        _ => {}
                    }
                }
            } else {
                self.gamepad_nav.repeat_dir = None;
            }
            if nav.is_rising("btn_south") || (nav.rt_down && !self.gamepad_nav.prev_rt) {
                self.gamepad_nav.preset_nav_select = true;
            }
            if nav.is_rising("btn_east") {
                self.gamepad_nav.preset_nav_open = false;
            }
            self.gamepad_nav.prev_pressed = nav.pressed.clone();
            self.gamepad_nav.prev_rt = nav.rt_down;
            self.gamepad_nav.prev_lt = nav.lt_down;
            ctx.request_repaint();
            return;
        }

        // ── LB/RB: switch tabs ───────────────────────────────────────────────
        // Only from the walk: inside a widget the bumpers are its own or nothing. Touch
        // Zones' line editing switches the focused PAD with them and its cards cycle zones,
        // an entered card list (Remapper, Map Action, a Lean list) jumps between its action
        // row and its cards - and in a widget that has no use for them, a tab switched
        // mid-edit took the selection from under the edit and left its undo step hanging.
        let tz_editing = self.gamepad_nav.edit_level != crate::gamepad_nav::EditLevel::Widget
            // The JSM editor reserves the bumpers from the moment it is
            // SELECTED, not just once entered: they choose which of its two
            // panes you are about to work in, so they have to belong to it
            // before you commit to one. Move the selection off the editor to get
            // tab switching back. (Not the editor of a module pinned whole: its
            // faders are stops of their own there, and it has no panes to pick.)
            || self.nav_jsm_takes_bumpers();
        // The layout's tabs (LB / RB unless rebound), in this patch only: a layout without
        // tabs does nothing with them. (It handed them to the patch tabs, so in a patch with
        // no layout tabs they took you to the next patch and switched its layout's tab; the
        // patch tabs have their own shortcut, Home + LB / RB.)
        // And like every shortcut the user assigns, never on a button the widget selected uses:
        // the layout's tabs bound to the triggers wait while a card widget cycles its filter
        // with them.
        let context = self.nav_context_buttons();
        let free = |chord: Option<&[String]>| {
            !chord.is_some_and(|c| c.iter().any(|p| context.contains(&p.as_str())))
        };
        let (next, prev) = (
            self.settings.layout_tab_next_chord.as_deref(),
            self.settings.layout_tab_prev_chord.as_deref(),
        );
        let tab_step = if free(next) && gn::combo_rising(&nav, next) {
            1
        } else if free(prev) && gn::combo_rising(&nav, prev) {
            -1
        } else {
            0
        };
        if !tz_editing && tab_step != 0 {
            let _ = self.step_layout_tab(ctx, tab_step);
        }

        // ── Undo / redo ──────────────────────────────────────────────────────
        if nav.is_rising("btn_ls") {
            let canvas = &mut self.tabs[self.active_tab].canvas;
            if canvas.can_undo() {
                canvas.undo();
            }
        }
        if nav.is_rising("btn_rs") {
            let canvas = &mut self.tabs[self.active_tab].canvas;
            if canvas.can_redo() {
                canvas.redo();
            }
        }

        // ── Cursor (right stick + gyro) ──────────────────────────────────────
        // Not while the pointer has the layout: the gyro, never quite still, would bring the
        // cursor back on its own. The right stick takes the layout back first (above).
        if !crate::widgets::pointer_owns(ctx) {
            self.update_nav_cursor(ctx, &nav, dt);
        }

        // ── Analog trigger context (default: RT = confirm/enter, LT = back) ──
        // Widget-specific trigger contexts (curve dot add/delete, remapper
        // filter cycle) are a planned follow-up; the default confirm/back
        // mapping below composes with the edit-level handling.
        let rt_rising = nav.rt_down && !self.gamepad_nav.prev_rt;
        let lt_rising = nav.lt_down && !self.gamepad_nav.prev_lt;
        self.gamepad_nav.prev_rt = nav.rt_down;
        self.gamepad_nav.prev_lt = nav.lt_down;

        // ── North: toggle the Easy left "Devices" panel (top nav level only) ──
        // North is otherwise unused at the base Widget level, so it doubles as the
        // panel Show/Hide. Suppressed inside slider edits / deeper edit levels
        // (where North is Reset/Recenter). Consumes the frame.
        if matches!(self.gamepad_nav.edit_level, gn::EditLevel::Widget)
            && self.gamepad_nav.left_edit.is_none()
            && nav.is_rising("btn_north")
        {
            self.easy_left_panel_collapsed = !self.easy_left_panel_collapsed;
            if self.easy_left_panel_collapsed {
                self.gamepad_nav.left_selected = None;
            }
            self.gamepad_nav.prev_pressed = nav.pressed.clone();
            ctx.request_repaint();
            return;
        }

        // ── Left I/O panel navigation (cursor + LS/D-pad) ────────────────────
        // The RS/gyro cursor and an LS/D-pad selection both point at left-panel
        // targets; South/RT acts on whichever is active (select input device,
        // toggle output, enter slider edit). While focus lives in the panel or a
        // slider edit is in progress, sub-patch handling is skipped. Returns true
        // when it consumed input.
        if self.nav_drive_left_panel(ctx, &nav, dt, rt_rising, lt_rising) {
            self.gamepad_nav.prev_pressed = nav.pressed.clone();
            ctx.request_repaint();
            return;
        }

        // ── Selection + edit on the active tab's sub-patch ───────────────────
        let outer_id = self.nav_active_subpatch_id();
        if let Some(outer_id) = outer_id {
            self.nav_drive_subpatch(ctx, outer_id, &nav, dt, rt_rising, lt_rising);
            self.nav_publish_subpatch_glow(ctx, outer_id);
        }

        self.gamepad_nav.prev_pressed = nav.pressed.clone();
        ctx.request_repaint();
    }

    /// The active tab's top-level sub-patch node (the one Easy-mode nav drives).
    /// Step the tab of the layout the pad is in `dir` along: the config overlay's while it's
    /// up and has the pad, else Easy mode's. `None` where that layout has no tabs; else
    /// whether the tab changed (not past either end). What was selected goes.
    pub(crate) fn step_layout_tab(&mut self, ctx: &egui::Context, dir: i32) -> Option<bool> {
        let config = crate::config_overlay::config_overlay_visible(ctx);
        if config {
            let c = &mut self.tabs[self.active_tab].config;
            let (tabs, active, selected, selection) = (
                c.layout_tabs.len(),
                &mut c.active_tab,
                &mut c.selected_item,
                &mut c.selected_items,
            );
            if tabs < 2 {
                return None;
            }
            let Some(k) = crate::canvas::viewer::stepped_tab(*active, tabs, dir) else {
                return Some(false);
            };
            *active = k;
            *selected = None;
            selection.clear();
        } else {
            if self.settings.ui_mode != settings::UiMode::Easy {
                return None;
            }
            // Easy mode's row runs through every sub-patch it shows, each one's
            // layout tabs in turn: stepping past a sub-patch's last tab shows the
            // next sub-patch.
            let tab = &mut self.tabs[self.active_tab];
            if crate::easy::subpatches::pages(&tab.canvas.snarl).len() < 2 {
                return None;
            }
            let Some((id, k)) =
                crate::easy::subpatches::stepped_page(&tab.canvas.snarl, tab.easy_state.shown, dir)
            else {
                return Some(false);
            };
            crate::easy::subpatches::show_page(
                &mut tab.canvas.snarl,
                &mut tab.easy_state.shown,
                id,
                k,
            );
        }
        self.gamepad_nav.module_part = None;
        self.gamepad_nav.module_field = None;
        self.gamepad_nav.module_part_item = None;
        Some(true)
    }

    /// Hand the gamepad-shortcut watcher the buttons the widget being worked in uses
    /// (`nav_context_buttons`) on `devices`, the pads driving nav this frame - none while nav
    /// isn't driving. Contextual buttons win: there, a shortcut the user assigned to a chord
    /// with one of them in it stands aside. Written only when it changes.
    fn publish_nav_claims(&self, devices: &[String]) {
        let pins: HashSet<String> = if devices.is_empty() {
            HashSet::new()
        } else {
            self.nav_context_buttons()
                .into_iter()
                .map(str::to_string)
                .collect()
        };
        let devices = if pins.is_empty() {
            HashSet::new()
        } else {
            devices.iter().cloned().collect()
        };
        let want = NavClaims { devices, pins };
        if self.nav_claims.read().map(|c| *c != want).unwrap_or(true) {
            if let Ok(mut c) = self.nav_claims.write() {
                *c = want;
            }
        }
    }

    /// Whether Easy mode's tab row has pages for LB / RB to step through - layout
    /// tabs, or sub-patches beside the primary.
    pub(crate) fn easy_layout_has_tabs(&self) -> bool {
        self.settings.ui_mode == settings::UiMode::Easy
            && crate::easy::subpatches::pages(&self.tabs[self.active_tab].canvas.snarl).len() >= 2
    }

    /// The sub-patch Easy mode shows in the active tab - the one its nav drives.
    pub(crate) fn nav_active_subpatch_id(&self) -> Option<egui_snarl::NodeId> {
        let tab = &self.tabs[self.active_tab];
        crate::easy::subpatches::shown(&tab.canvas.snarl, tab.easy_state.shown)
    }

    /// Publish the sub-patch nav glow for `outer_id` (selection ring + the
    /// mapping-card glow) from the current edit level.
    /// On a stop of a module pinned whole (selected in the sub-patch `outer_id`, or the
    /// config overlay's focused pin): publish it - the part, the field, whether it's worked in
    /// - for the host to ring it rather than the whole widget (`module_part_focus_rect`).
    pub(crate) fn nav_publish_module_part_focus(
        &self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
    ) {
        let Some(part) = self.gamepad_nav.module_part.clone() else {
            return;
        };
        let worked = self.gamepad_nav.edit_level != crate::gamepad_nav::EditLevel::Widget;
        let field = self.gamepad_nav.module_field;
        if let Some(inner) = self.nav_selected_inner_node(outer_id) {
            let pass = ctx.cumulative_pass_nr();
            ctx.data_mut(|d| {
                d.insert_temp(
                    crate::canvas::viewer::module_part_focus_id(inner.0),
                    (pass, part, field, worked),
                )
            });
        }
    }

    pub(crate) fn nav_publish_subpatch_glow(
        &self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
    ) {
        // On a stop of a module pinned whole, the host rings that stop.
        self.nav_publish_module_part_focus(ctx, outer_id);
        // Presence of the key means "draw the nav selection glow"; value =
        // is-editing.
        let editing = matches!(
            self.gamepad_nav.edit_level,
            crate::gamepad_nav::EditLevel::Editing
                | crate::gamepad_nav::EditLevel::CurveDots
                | crate::gamepad_nav::EditLevel::CurveDot
                | crate::gamepad_nav::EditLevel::RemapScroll
                | crate::gamepad_nav::EditLevel::RemapMove
                | crate::gamepad_nav::EditLevel::TzCards
        );
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::new(("gp_nav_glow", outer_id.0)), (pass, editing))
        });
        // The mapping-card glow: the body paints it once it has rendered, from
        // the rects it publishes this pass (NOT inside the remapper body's child
        // layer — that deadlocks epaint).
        if matches!(
            self.gamepad_nav.edit_level,
            crate::gamepad_nav::EditLevel::RemapScroll
                | crate::gamepad_nav::EditLevel::RemapCard
                | crate::gamepad_nav::EditLevel::RemapMove
                | crate::gamepad_nav::EditLevel::TzCards
        ) {
            self.nav_request_remap_card_glow(ctx, outer_id);
        }
    }

    /// Selection + value-edit handling within the sub-patch identified by
    /// `outer_id`. Splits into widget-level (move selection) and editing-level
    /// (adjust the focused control).
    fn nav_drive_subpatch(
        &mut self,
        ctx: &egui::Context,
        outer_id: egui_snarl::NodeId,
        nav: &crate::gamepad_nav::NavInput,
        dt: f32,
        rt_rising: bool,
        lt_rising: bool,
    ) {
        use crate::gamepad_nav::{self as gn, EditLevel, NavDir};

        // Editing a row entered from one of its fields (a module pinned whole): the walk's
        // stop follows the field being edited, so it's where the walk goes on from after.
        if self.gamepad_nav.edit_level == EditLevel::Editing
            && self.gamepad_nav.module_field.is_some()
        {
            self.gamepad_nav.module_field = Some(self.gamepad_nav.field_index);
        }

        // Resolve directional intent: dpad = discrete; stick = auto-repeat.
        let mut step_dir: Option<NavDir> = None;
        if nav.is_rising("dpad_up") {
            step_dir = Some(NavDir::Up);
        } else if nav.is_rising("dpad_down") {
            step_dir = Some(NavDir::Down);
        } else if nav.is_rising("dpad_left") {
            step_dir = Some(NavDir::Left);
        } else if nav.is_rising("dpad_right") {
            step_dir = Some(NavDir::Right);
        }

        // Left-stick auto-repeat. Magnitude scales speed. A multi-field editor
        // being edited engages sooner — see `FIELD_STICK_ENGAGE`.
        let engage = if self.gamepad_nav.edit_level == EditLevel::Editing
            && matches!(self.nav_selected_kind(outer_id), NavWidgetKind::MultiField)
        {
            gn::FIELD_STICK_ENGAGE
        } else {
            0.5
        };
        let mag = nav.lstick.length();
        let rate = 6.0 + ((mag - 0.5) / 0.5).clamp(0.0, 1.0) * 12.0;
        // Across the widgets the walk is 8-way: they're laid out in two
        // dimensions, and a diagonal is the way to one that sits off both axes.
        // Inside one (a list, a row of fields) it stays the four directions.
        let mut step: Option<gn::NavStep> = None;
        if self.gamepad_nav.edit_level == EditLevel::Widget {
            let dpad = self.gamepad_nav.dpad_step(nav);
            let stick = self.gamepad_nav.stick_repeat(nav.lstick, engage, rate, dt);
            step = dpad.or(stick);
        } else if let Some(sd) = gn::stick_dir_past(nav.lstick, engage) {
            if self.gamepad_nav.repeat_dir != Some(sd) {
                self.gamepad_nav.repeat_dir = Some(sd);
                self.gamepad_nav.repeat_accum = 1.0; // immediate first step
            }
            self.gamepad_nav.repeat_accum += dt * rate;
            if self.gamepad_nav.repeat_accum >= 1.0 {
                self.gamepad_nav.repeat_accum -= 1.0;
                if step_dir.is_none() {
                    step_dir = Some(sd);
                }
            }
        } else {
            self.gamepad_nav.repeat_dir = None;
            self.gamepad_nav.repeat_accum = 0.0;
        }

        // Select on a JSM fader that splits or joins: walked onto or entered, the same.
        if matches!(
            self.gamepad_nav.edit_level,
            EditLevel::Widget | EditLevel::Editing
        ) && self.nav_jsm_pair_select(ctx, outer_id, nav)
        {
            return;
        }

        match self.gamepad_nav.edit_level {
            EditLevel::Widget => {
                // Move along the walk's stops: each widget, and on a module pinned whole each of
                // its fields and parts (`nav_easy_stops`) - nothing to go into and out of.
                if let Some(step) = step {
                    let stops = self.nav_easy_stops(ctx, outer_id);
                    let cur = self.nav_easy_stop_at(outer_id, &stops);
                    let next = cur.and_then(|c| {
                        gn::step_in_lane(
                            &mut self.gamepad_nav.easy_lane,
                            outer_id.0 as u64,
                            (c, stops[c].3),
                            stops
                                .iter()
                                .enumerate()
                                .filter(|(j, _)| *j != c)
                                .map(|(j, s)| (j, s.3)),
                            step,
                        )
                    });
                    // Seamless cross LEFT into the Devices panel: when already at the left-most
                    // stop (a real selection with nothing left of it) and the panel is visible,
                    // hand focus to the panel instead of staying put. Consumes this frame; the
                    // panel takes over next frame.
                    if step == gn::NavStep::LEFT
                        && cur.is_some()
                        && next.is_none()
                        && !self.easy_left_panel_collapsed
                    {
                        let targets: Vec<gn::LeftNavTarget> = ctx
                            .data(|d| {
                                d.get_temp::<(u64, Vec<gn::LeftNavTarget>)>(gn::left_targets_id())
                            })
                            .map(|(_, t)| t)
                            .unwrap_or_default();
                        if let Some(idx) =
                            gn::nearest_target_rect_in_dir(&targets, None, NavDir::Left)
                        {
                            self.gamepad_nav.left_selected = Some(idx);
                            self.gamepad_nav.repeat_dir = None;
                            self.gamepad_nav.repeat_accum = 0.0;
                            return;
                        }
                    }
                    // Nothing selected yet: the top-left-most stop.
                    let next = next.or_else(|| {
                        cur.is_none()
                            .then(|| {
                                stops
                                    .iter()
                                    .enumerate()
                                    .min_by(|a, b| {
                                        (a.1 .3.top(), a.1 .3.left())
                                            .partial_cmp(&(b.1 .3.top(), b.1 .3.left()))
                                            .unwrap_or(std::cmp::Ordering::Equal)
                                    })
                                    .map(|(j, _)| j)
                            })
                            .flatten()
                    });
                    if let Some(j) = next {
                        let stop = stops[j].clone();
                        self.nav_select_easy_stop(outer_id, &stop);
                    }
                }
                // If the RS/gyro cursor is visible, RT/South first MOVES the walk to the stop
                // the cursor is over (the cursor's whole point: visually pick the target). Only
                // then do we act on it. Falls through to act on the existing selection when the
                // cursor isn't over any stop.
                if (nav.is_rising("btn_south") || rt_rising) && self.gamepad_nav.cursor_visible {
                    if let Some(stop) = self.nav_cursor_hit_stop(ctx, outer_id) {
                        self.nav_select_easy_stop(outer_id, &stop);
                    }
                }
                // On a section heading of a module pinned whole: South folds or unfolds it.
                if (nav.is_rising("btn_south") || rt_rising)
                    && self.nav_flip_section_fold(ctx, outer_id)
                {
                    return;
                }
                let kind = self.nav_selected_kind(outer_id);
                // On a field of a module pinned whole that flips (a toggle in a row): South
                // flips it there and then.
                if (nav.is_rising("btn_south") || rt_rising)
                    && matches!(kind, NavWidgetKind::MultiField | NavWidgetKind::Value)
                {
                    if let Some(k) = self.gamepad_nav.module_field {
                        if self.nav_flip_toggle_field(outer_id, k) {
                            return;
                        }
                    }
                }
                // Response curve: South ENTERS the curve (dot navigation). Once
                // inside, LT/RT add/remove dots and South again edits a dot.
                if matches!(kind, NavWidgetKind::Curve) {
                    if nav.is_rising("btn_south") || rt_rising {
                        self.gamepad_nav.edit_level = EditLevel::CurveDots;
                        self.gamepad_nav.curve_return_level = EditLevel::Widget;
                        self.gamepad_nav.curve_dot = 0;
                        self.gamepad_nav.curve_sustain_focus = false;
                        self.gamepad_nav.edit_baseline = Some(Box::new(
                            self.tabs[self.active_tab].canvas.snapshot_for_undo(),
                        ));
                    }
                    let _ = lt_rising;
                } else if matches!(kind, NavWidgetKind::Remapper) {
                    // Remapper / Map Action / Combiner / Lean: South ENTERS the
                    // widget (scroll mode — up/down scrolls the mapping list,
                    // North arms Learn/capture, LT/RT cycle the filter, East
                    // exits). RT/LT also cycle the filter directly at widget
                    // level for quick access without entering.
                    if nav.is_rising("btn_south") {
                        self.gamepad_nav.edit_level = EditLevel::RemapScroll;
                    } else if rt_rising || lt_rising {
                        if let Some(inner) = self.nav_selected_inner_node(outer_id) {
                            let dir = if rt_rising { 1 } else { -1 };
                            crate::canvas::viewer::nav_cycle_remapper_filter(ctx, inner.0, dir);
                        }
                    }
                } else if matches!(kind, NavWidgetKind::TouchZones) {
                    // Touch Zones pad: South ENTERS line editing (TzLines). Seed
                    // the focused line at the first interior divider of the pad
                    // and snapshot for one coalesced undo entry across the edit.
                    if nav.is_rising("btn_south") {
                        self.nav_tz_enter(outer_id);
                    }
                } else if matches!(kind, NavWidgetKind::TouchZoneCards) {
                    // Touch Zones cards: South ENTERS the zone-tab + Learn flow.
                    if nav.is_rising("btn_south") {
                        self.gamepad_nav.edit_level = EditLevel::TzCards;
                    }
                } else {
                    // South / RT → act on the selected widget by kind.
                    if nav.is_rising("btn_south") || rt_rising {
                        match kind {
                            NavWidgetKind::Toggle => {
                                // Switch: toggle immediately, one undo entry.
                                let base = self.tabs[self.active_tab].canvas.snapshot_for_undo();
                                if self.nav_toggle_switch(outer_id) {
                                    self.tabs[self.active_tab]
                                        .canvas
                                        .commit_undo_if_changed(base);
                                }
                            }
                            NavWidgetKind::Value
                            | NavWidgetKind::Dropdown
                            | NavWidgetKind::MultiField => {
                                self.gamepad_nav.edit_level = EditLevel::Editing;
                                self.gamepad_nav.fine_increment = false;
                                // On a field of a module pinned whole: that field.
                                self.gamepad_nav.field_index =
                                    self.gamepad_nav.module_field.unwrap_or(0);
                                // Snapshot for a single coalesced undo entry on exit.
                                self.gamepad_nav.edit_baseline = Some(Box::new(
                                    self.tabs[self.active_tab].canvas.snapshot_for_undo(),
                                ));
                                // Dropdown: open its real popup so all options are
                                // visible while cycling (the pinned combo is a
                                // custom button with an egui-memory popup flag).
                                if matches!(kind, NavWidgetKind::Dropdown) {
                                    self.nav_set_dropdown_popup(ctx, outer_id, true);
                                }
                            }
                            // Curve / Remapper / TouchZones(+Cards) are handled by
                            // the dedicated branches above; unreachable here.
                            NavWidgetKind::Curve
                            | NavWidgetKind::Remapper
                            | NavWidgetKind::TouchZones
                            | NavWidgetKind::TouchZoneCards
                            | NavWidgetKind::None => {}
                        }
                    }
                    let _ = lt_rising; // no back action at widget level
                }
            }
            EditLevel::Editing => {
                let kind = self.nav_selected_kind(outer_id);
                // The JSM editor spends LT on its own config tabs, so there LT
                // does not also back out — East still does, and East is the
                // button people reach for anyway.
                let lt_exits = lt_rising && !self.nav_jsm_editor_selected();
                // A JSM command list drawn over the editor takes East for
                // itself: while it is up, "back" means close the list, not
                // leave the widget you opened it from. (The calibration panel
                // that used to unfold the same way is gone - calibrating is on the
                // config overlay now - and a `cal_open` a patch saved from then
                // must not hold East: it left the pad stuck in the editor.)
                let panel_up = self.nav_jsm_list_open(ctx);
                // East / LT / back → exit to widget level, committing the edit
                // as one undo entry if anything actually changed.
                if (nav.is_rising("btn_east") && !panel_up) || lt_exits {
                    self.gamepad_nav.edit_level = EditLevel::Widget;
                    self.nav_set_dropdown_popup(ctx, outer_id, false);
                    if let Some(baseline) = self.gamepad_nav.edit_baseline.take() {
                        self.tabs[self.active_tab]
                            .canvas
                            .commit_undo_if_changed(*baseline);
                    }
                } else if matches!(kind, NavWidgetKind::MultiField) {
                    // Unified multi-field editor: left/right pick a field, up/down
                    // & stick edit it, West=fine, North=reset, South=cycle/toggle.
                    self.nav_drive_fields(
                        ctx, outer_id, nav, dt, step_dir, rt_rising, lt_rising, mag,
                    );
                } else if matches!(kind, NavWidgetKind::Dropdown) {
                    // Real Dropdown (dynamic options param): up/down or South/RT
                    // cycles; South/RT also confirm-exits to widget level.
                    if let Some(dir) = step_dir {
                        let d = match dir {
                            NavDir::Down | NavDir::Right => 1,
                            NavDir::Up | NavDir::Left => -1,
                        };
                        self.nav_cycle_dropdown(outer_id, d);
                    }
                    if nav.is_rising("btn_south") || rt_rising {
                        self.gamepad_nav.edit_level = EditLevel::Widget;
                        self.nav_set_dropdown_popup(ctx, outer_id, false);
                        if let Some(baseline) = self.gamepad_nav.edit_baseline.take() {
                            self.tabs[self.active_tab]
                                .canvas
                                .commit_undo_if_changed(*baseline);
                        }
                    }
                } else {
                    let _ = rt_rising;
                    // West → toggle fine increments (knob/constant).
                    if nav.is_rising("btn_west") {
                        self.gamepad_nav.fine_increment = !self.gamepad_nav.fine_increment;
                    }
                    // North → reset to default.
                    if nav.is_rising("btn_north") {
                        self.nav_reset_selected(outer_id);
                    }
                    if matches!(kind, NavWidgetKind::Value) {
                        // Knob/constant: linear normalized nudge.
                        let fine = self.gamepad_nav.fine_increment;
                        let base_step = if fine { 0.005 } else { 0.02 };
                        let mut delta = 0.0f32;
                        if let Some(dir) = step_dir {
                            let s = match dir {
                                NavDir::Right | NavDir::Up => 1.0,
                                NavDir::Left | NavDir::Down => -1.0,
                            };
                            delta += s * base_step;
                        }
                        // A JSM setting that hands the left stick to the game so
                        // you can feel it must be adjusted with the other one.
                        let stick = self
                            .nav_selected_element(outer_id)
                            .and_then(|(m, e)| {
                                (m == "module.jsm")
                                    .then(|| {
                                        crate::canvas::viewer::jsm_knob_name_of(&e)
                                            .map(str::to_string)
                                    })
                                    .flatten()
                            })
                            .filter(|name| self.nav_tuning_takes_lstick(outer_id, name))
                            .map(|_| nav.rstick)
                            .unwrap_or(nav.lstick);
                        if stick.length() > 0.5 {
                            let sens = if fine { 0.15 } else { 0.6 };
                            delta += stick.x * sens * dt;
                        }
                        if delta != 0.0 {
                            self.nav_adjust_selected(outer_id, delta);
                        }
                    }
                }
            }
            EditLevel::CurveDots => {
                self.nav_drive_curve_dots(ctx, outer_id, nav, step_dir, rt_rising, lt_rising);
            }
            EditLevel::CurveDot => {
                self.nav_drive_curve_dot(ctx, outer_id, nav, dt, step_dir, rt_rising, lt_rising);
            }
            EditLevel::RemapScroll => {
                self.nav_drive_remapper(ctx, outer_id, nav, dt, step_dir, rt_rising, lt_rising);
            }
            EditLevel::RemapCard => {
                self.nav_drive_remap_card(ctx, outer_id, nav, dt, step_dir, rt_rising, mag);
            }
            EditLevel::RemapMove => {
                self.nav_drive_remap_move(ctx, outer_id, nav, step_dir);
            }
            EditLevel::TzLines | EditLevel::TzGrab => {
                self.nav_drive_touch_zones(
                    ctx, outer_id, nav, dt, step_dir, rt_rising, lt_rising, mag,
                );
            }
            EditLevel::TzCards => {
                self.nav_drive_tz_cards(ctx, outer_id, nav, step_dir, rt_rising, lt_rising);
            }
        }
    }

    /// Enter the Alt+Tab window switcher: hold Alt and tap Tab once. Keeps
    /// Alt held while Select stays down; releasing Select commits.
    fn enter_alt_tab(&mut self, _dev_id: &str, ctx: &egui::Context) {
        // Alt-tabbing away from a pinned FlexInput is self-defeating: it
        // would stay always-on-top over whatever window the user switches
        // to. Un-pin as part of entering the switcher.
        self.unpin_quietly(ctx, true);
        #[cfg(any(windows, target_os = "linux"))]
        {
            // Linux: the tapper watches Select itself, through the same signals
            // nav reads, since this thread may stop while the switcher is up.
            #[cfg(target_os = "linux")]
            let select_held = {
                let signals = Arc::clone(&self.proc_device_signals);
                let navs = Arc::clone(&self.nav_enabled_devices);
                move || {
                    let Ok(navs) = navs.read() else { return false };
                    signals.load().iter().any(|((dev, pin), v)| {
                        pin == "btn_back" && matches!(v, Signal::Bool(true)) && navs.contains(dev)
                    })
                }
            };
            let tapper = self
                .gamepad_nav
                .key_tapper
                .get_or_insert_with(flexinput_virtual::UiKeyTapper::new);
            #[cfg(windows)]
            tapper.alt_down();
            #[cfg(target_os = "linux")]
            tapper.alt_down_while(select_held);
            tapper.tap("tab");
        }
        self.gamepad_nav.alt_tab_active = true;
        self.gamepad_nav.rs_arrow_armed = true;
    }

    /// Drive the active Alt+Tab switcher: while Select is held, right-stick
    /// flicks tap arrow keys (one per flick). Releasing Select releases Alt.
    fn drive_alt_tab(&mut self, _dev_id: &str, nav: &crate::gamepad_nav::NavInput) {
        // Released Select → commit.
        if !nav.pressed.contains("btn_back") {
            self.alt_tab_release();
            return;
        }
        #[cfg(any(windows, target_os = "linux"))]
        {
            let rs = nav.rstick;
            let mag = rs.length();
            if self.gamepad_nav.rs_arrow_armed && mag > 0.6 {
                let dir = if rs.x.abs() >= rs.y.abs() {
                    if rs.x >= 0.0 {
                        "arrowright"
                    } else {
                        "arrowleft"
                    }
                } else {
                    // Screen Y grows downward; stick +y is up.
                    if rs.y >= 0.0 {
                        "arrowup"
                    } else {
                        "arrowdown"
                    }
                };
                if let Some(tapper) = &mut self.gamepad_nav.key_tapper {
                    tapper.tap(dir);
                }
                self.gamepad_nav.rs_arrow_armed = false;
            } else if mag < 0.3 {
                self.gamepad_nav.rs_arrow_armed = true;
            }
        }
    }

    /// Release a held Alt (ends the switcher) and clear switcher state.
    fn alt_tab_release(&mut self) {
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(tapper) = &mut self.gamepad_nav.key_tapper {
            tapper.alt_up();
        }
        self.gamepad_nav.alt_tab_active = false;
        self.gamepad_nav.rs_arrow_armed = true;
    }

    /// Pins acceptable in a shortcut chord: every bool button on the pad
    /// (face / shoulder / digital-trigger / stick-click / dpad / system). No
    /// pin is excluded — North is just as bindable as any other.
    const CHORD_PINS: &[&str] = &[
        "btn_south",
        "btn_east",
        "btn_west",
        "btn_north",
        "btn_lb",
        "btn_rb",
        "btn_lt_dig",
        "btn_rt_dig",
        "btn_ls",
        "btn_rs",
        "btn_start",
        "btn_back",
        "btn_guide",
        "btn_touchpad",
        "btn_mute",
        "btn_capture",
        "dpad_up",
        "dpad_down",
        "dpad_left",
        "dpad_right",
    ];

    /// System buttons allowed to bind a shortcut ON THEIR OWN (no combo): the
    /// Guide/PS/Home button and the Capture / Mic-mute button. These are almost
    /// never used by in-game mappings, so a single press is safe — unless the
    /// user HAS mapped one, in which case `chord_draft_acceptable` still requires
    /// a combo. Every other button must be part of a 2+ combo.
    const STANDALONE_CHORD_PINS: &[&str] = crate::guide_watcher::STANDALONE_CHORD_PINS;

    /// True when a captured chord draft may be committed: a 2+ combo always, or a
    /// single standalone-allowed system button that isn't already used by a
    /// mapping in any tab. A single ordinary button is rejected (keep listening).
    fn chord_draft_acceptable(&self, draft: &[String]) -> bool {
        // The layout-tab buttons: any navigation buttons, one or more (East alone backs out).
        if self.gamepad_nav.chord_learn.is_some_and(|t| t.in_app()) {
            return !draft.is_empty()
                && draft != ["btn_east"]
                && draft
                    .iter()
                    .all(|p| crate::gamepad_nav::NAV_BUTTONS.contains(&p.as_str()));
        }
        match draft.len() {
            0 => false,
            1 => {
                let pin = draft[0].as_str();
                Self::STANDALONE_CHORD_PINS.contains(&pin) && !self.shortcut_button_taken(pin)
            }
            _ => true,
        }
    }

    /// True when `pin` is read as a mapping input in any tab's patch (top-level
    /// or a nested sub-patch), so it shouldn't double as a standalone shortcut.
    fn shortcut_button_taken(&self, pin: &str) -> bool {
        self.tabs
            .iter()
            .any(|t| crate::canvas::viewer::pin_used_as_mapping_input(&t.canvas.snarl, pin))
    }

    /// Shortcut-chord capture for the DESKTOP Settings window (mouse-started
    /// learn, gamepad panel closed). Aggregates held chord pins across all
    /// connected non-MIDI gamepads (no nav-mode requirement), arm-idles once,
    /// and latches the combo on full release. No button is excluded.
    fn drive_chord_learn_desktop(&mut self) {
        let excluded = self.own_virtual_device_ids();
        let mut held: Vec<String> = Vec::new();
        for d in self
            .devices
            .iter()
            .filter(|d| {
                !matches!(
                    d.kind,
                    flexinput_devices::ControllerKind::MidiIn
                        | flexinput_devices::ControllerKind::MidiOut
                )
            })
            .filter(|d| !excluded.contains(&d.id))
        {
            for pin in Self::CHORD_PINS {
                let down = self
                    .last_signals
                    .get(&(d.id.clone(), pin.to_string()))
                    .map(|s| s.as_bool())
                    .unwrap_or(false);
                if down && !held.iter().any(|q| q == pin) {
                    held.push(pin.to_string());
                }
            }
        }
        let held_any = !held.is_empty();
        if !self.gamepad_nav.chord_arm_idle {
            if !held_any {
                self.gamepad_nav.chord_arm_idle = true;
            }
            return;
        }
        for pin in &held {
            if !self.gamepad_nav.chord_draft.iter().any(|q| q == pin) {
                self.gamepad_nav.chord_draft.push(pin.clone());
            }
        }
        if !held_any && !self.gamepad_nav.chord_draft.is_empty() {
            let draft = std::mem::take(&mut self.gamepad_nav.chord_draft);
            // Combos (>= 2) always latch; a single Guide/Capture/Mic button
            // latches only if it isn't already mapped. East-alone cancels; any
            // other single button is rejected (keep listening).
            if !self.chord_draft_acceptable(&draft) {
                self.gamepad_nav.chord_arm_idle = false;
                if draft == ["btn_east"] {
                    self.gamepad_nav.chord_learn = None;
                }
                return;
            }
            self.commit_chord(draft);
        }
    }

    /// Shortcut-chord capture, driven from inside the gamepad settings panel
    /// while a ChordLearn row is learning. Mirrors the widget Learn flow: the
    /// panel stays open and shows the listening state, we wait for the device
    /// to go idle ONCE (arm-idle) so the South that started the capture isn't
    /// swept in, accumulate every held button while the user presses the combo,
    /// and LATCH into the target setting the moment everything releases (after
    /// at least one button was held). East aborts with no binding written.
    fn drive_gp_chord_capture(&mut self, nav: &crate::gamepad_nav::NavInput) {
        let held: Vec<String> = Self::CHORD_PINS
            .iter()
            .filter(|p| nav.pressed.contains(**p))
            .map(|p| p.to_string())
            .collect();
        let held_any = !held.is_empty();

        // Arm-idle: don't accumulate until the device has gone fully idle once
        // since learn started — otherwise the (still-held) South that opened the
        // capture lands in the combo.
        if !self.gamepad_nav.chord_arm_idle {
            if !held_any {
                self.gamepad_nav.chord_arm_idle = true;
            }
            return;
        }

        // Accumulate the held chord (union over the press) — East included, so a
        // combo CAN contain East as long as it is pressed together with at least
        // one other button.
        for pin in &held {
            if !self.gamepad_nav.chord_draft.iter().any(|q| q == pin) {
                self.gamepad_nav.chord_draft.push(pin.clone());
            }
        }

        // On full release, interpret the captured draft.
        if !held_any && !self.gamepad_nav.chord_draft.is_empty() {
            let draft = std::mem::take(&mut self.gamepad_nav.chord_draft);
            // Combos (>= 2) always latch; a single Guide/Capture/Mic button
            // latches only if it isn't already mapped. East-alone cancels the
            // capture (back); any other single button is rejected (keep listening).
            if !self.chord_draft_acceptable(&draft) {
                self.gamepad_nav.chord_arm_idle = false;
                if draft == ["btn_east"] {
                    self.gamepad_nav.chord_learn = None; // cancel
                }
                return;
            }
            self.commit_chord(draft);
        }
    }

    /// Latch a captured combo into the active `chord_learn` target and exit
    /// capture. Shared by the gamepad-panel and desktop-window capture paths.
    fn commit_chord(&mut self, chord: Vec<String>) {
        use crate::gamepad_nav::ChordTarget;
        self.gamepad_nav.chord_arm_idle = false;
        let single = chord.len() == 1;
        let target = self.gamepad_nav.chord_learn.take();
        if let Some(t) = target {
            *self.settings.chord_mut(t) = Some(chord);
        }
        // A single-button shortcut can't be "on press" (it would fire the instant
        // the button is touched, even as part of another combo). Nudge a
        // default/"down" mode to "long" so a standalone Guide/Capture is safe.
        if single && !target.is_some_and(ChordTarget::in_app) {
            let mode = target.and_then(|t| self.settings.chord_mode_mut(t));
            if let Some(m) = mode {
                if m == "down" {
                    *m = "long".to_string();
                }
            }
        }
        self.settings_dirty = true;
    }

    /// Move the right-stick + gyro cursor, kept inside the widget the pad is
    /// working on (`app::nav::nav_cursor`): the curve's graph, the card list's
    /// visible band, the widget's rect. An overflowing card list scrolls under
    /// the pointer by resting on its band's edge. At the walk the cursor roams
    /// the window, as it always did: pointing at a widget is how it is entered.
    fn update_nav_cursor(
        &mut self,
        ctx: &egui::Context,
        nav: &crate::gamepad_nav::NavInput,
        dt: f32,
    ) {
        // Gyro values are normalized dps/2000 (GYRO_REF_DPS), so a ~200°/s turn
        // is ≈0.1. Scale so that maps to a gentle ~150 px/s fine nudge.
        const GYRO_FINE: f32 = 3000.0; // px/s per normalized-gyro unit, while visible
        let outer_id = self.nav_active_subpatch_id();
        let lock = self.nav_cursor_lock_for(ctx, outer_id);
        self.nav_cursor_drive(
            lock,
            ctx.content_rect(),
            nav.rstick,
            egui::vec2(nav.gyro_yaw, nav.gyro_pitch),
            GYRO_FINE,
            1e-3,
            dt,
        );
        // A list that overflows scrolls under the pointer: park it against the
        // widget's edge and the cards glide to meet it. It has to keep the frames
        // coming while the pointer stays there.
        if self.nav_publish_cursor_scroll(ctx, outer_id, lock, dt) {
            ctx.request_repaint();
        }
    }

    /// The RS/gyro cursor reticle texture, lazily rasterized + uploaded (tinted
    /// with the selection accent). Shared by the main-window cursor and the
    /// config overlay so both draw the SAME cursor. Returns a cheap handle clone.
    pub(crate) fn nav_cursor_tex(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        if self.gamepad_nav.cursor_tex.is_none() {
            const CURSOR_SVG: &str = include_str!("../../../app/assets/flair_circle_target_с.svg");
            let accent = ctx.style().visuals.selection.stroke.color;
            if let Some(img) = crate::canvas::viewer::rasterize_svg_recolored(
                CURSOR_SVG, 128, 128, "override", accent,
            ) {
                let tex = ctx.load_texture("gp_nav_cursor", img, egui::TextureOptions::LINEAR);
                self.gamepad_nav.cursor_tex = Some(tex);
            }
        }
        self.gamepad_nav.cursor_tex.clone()
    }

    /// Draw the right-stick/gyro cursor overlay when visible.
    fn draw_nav_cursor(&mut self, ctx: &egui::Context) {
        if !self.gamepad_nav.cursor_visible {
            return;
        }
        // The config overlay draws its OWN cursor in its viewport; skip the
        // main-window one while it's summoned, or both show at once (the same
        // `cursor_pos` painted in two viewports).
        if crate::config_overlay::config_overlay_visible(ctx) {
            return;
        }
        if self.nav_cursor_tex(ctx).is_none() {
            return;
        }
        let Some(tex) = &self.gamepad_nav.cursor_tex else {
            return;
        };
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("gp_nav_cursor_layer"),
        ));
        let size = egui::vec2(56.0, 56.0);
        let rect = egui::Rect::from_center_size(self.gamepad_nav.cursor_pos, size);
        painter.image(
            tex.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        ctx.request_repaint();
    }

    /// Switch the active tab and refresh the I/O thread's device id filter.
    /// Devices in the shared pool that the new tab doesn't reference are
    /// silenced (`reset_outputs()`) immediately so a drifting axis from
    /// the old tab doesn't leak into the new tab's idle frame.
    fn set_active_tab(&mut self, idx: usize) {
        if idx == self.active_tab {
            return;
        }
        self.active_tab = idx;
        self.refresh_active_tab_device_ids();
        // Silence everything not referenced by the new active tab. The I/O
        // thread will keep silencing them each tick; this immediate pass
        // matters because the I/O thread runs at the polling rate (default
        // 500 Hz) and the UI thread controls flush ordering on tab switch.
        let active_ids = self.active_tab_device_ids.read().unwrap().clone();
        let mut devs = self.shared_virtual_devices.lock().unwrap();
        for dev in devs.iter_mut() {
            if !active_ids.contains(dev.id()) {
                dev.reset_outputs();
            }
        }
    }

    /// Forget every copied cluster the app is holding: the shared
    /// `app_clipboard`, and each canvas's own copy of it — all tabs and all open
    /// sub-patch editors.
    ///
    /// Clearing has to be app-wide because seeding is: a canvas that keeps a copy
    /// pastes it on Ctrl+V, and an inner editor seeds from `app_clipboard` the
    /// moment its own clipboard is empty. Dropping one of the two would bring the
    /// others straight back.
    fn clear_all_clipboards(&mut self) {
        self.app_clipboard = None;
        self.app_clipboard_from_inner = false;
        for tab in self.tabs.iter_mut() {
            tab.canvas.clear_clipboard();
        }
        for editor in self.sub_patch_editors.iter_mut() {
            editor.canvas.clear_clipboard();
        }
    }

    /// Rebuild `active_tab_device_ids` from the current active tab's
    /// canvas. Cheap; call whenever the canvas content changes in a way
    /// that adds/removes a device.sink node.
    fn refresh_active_tab_device_ids(&self) {
        let ids: HashSet<String> =
            snarl_virtual_device_ids(&self.tabs[self.active_tab].canvas.snarl)
                .into_iter()
                .collect();
        // Write only when the set actually changed. This is called once per
        // frame (so a feedback-source device's id is reliably present for the
        // I/O thread's output routing — it used to be refreshed only on canvas
        // events, leaving the set stale so HIDMaestro rumble never routed to the
        // physical pad). The change-guard keeps the steady state to a cheap
        // read-lock + compare, avoiding write-lock contention with the I/O
        // thread that reads this set every tick.
        if *self.active_tab_device_ids.read().unwrap() == ids {
            return;
        }
        *self.active_tab_device_ids.write().unwrap() = ids;
    }

    /// Drain completed device-ops worker results and apply them to the shared
    /// pool. Called once at the top of `update()`. Devices only enter the pool
    /// here — after they're fully built — which is what keeps the I/O thread from
    /// ever `flush()`ing a half-initialized section (the startup-race wedge).
    fn drain_device_op_results(&mut self) {
        use crate::device_ops::DeviceOpResult;
        // Collect first so we don't hold the pool lock across the channel drain.
        let results: Vec<DeviceOpResult> = self.device_ops.rx.try_iter().collect();
        if results.is_empty() {
            return;
        }
        let mut pool = self.shared_virtual_devices.lock().unwrap();
        for res in results {
            match res {
                DeviceOpResult::Created { device } => {
                    let id = device.id().to_string();
                    self.pending_device_ids.remove(&id);
                    // Guard against a duplicate (e.g. two enqueues raced): replace
                    // any existing entry with the same id rather than doubling up.
                    if !pool.iter().any(|d| d.id() == id) {
                        pool.push(device);
                    }
                }
                DeviceOpResult::Removed { device_id } => {
                    self.pending_device_ids.remove(&device_id);
                }
                DeviceOpResult::Reinstalled { devices, errors } => {
                    for device in devices {
                        let id = device.id().to_string();
                        self.pending_device_ids.remove(&id);
                        if !pool.iter().any(|d| d.id() == id) {
                            pool.push(device);
                        }
                    }
                    if !errors.is_empty() {
                        let msg = errors.join("; ");
                        eprintln!("[device-ops] reinstall completed with issues: {msg}");
                        self.last_device_op_error = Some(msg);
                    } else {
                        self.last_device_op_error = None;
                    }
                }
                DeviceOpResult::Uninstalled { errors } => {
                    if !errors.is_empty() {
                        let msg = errors.join("; ");
                        eprintln!("[device-ops] uninstall completed with issues: {msg}");
                        self.last_device_op_error = Some(msg);
                    } else {
                        self.last_device_op_error = None;
                    }
                }
                DeviceOpResult::Failed { device_id, error } => {
                    self.pending_device_ids.remove(&device_id);
                    // Don't auto-retry a failed build every frame; require a
                    // remove+re-add (or driver reinstall) to try again.
                    self.failed_device_ids.insert(device_id.clone());
                    eprintln!("[device-ops] create '{device_id}' failed: {error}");
                    self.last_device_op_error = Some(error);
                }
            }
        }
    }

    /// Paint the full-window modal overlay while a device op is in flight. Dims
    /// the background, swallows all input (so no conflicting action can start),
    /// and shows a spinner + the worker's current label/detail. No-op when idle.
    fn draw_device_op_overlay(&self, ctx: &egui::Context) {
        let progress = match self.device_ops.progress.lock() {
            Ok(g) => g.clone(),
            Err(_) => None,
        };
        let Some(progress) = progress else { return };

        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::new("device_op_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                // Cover the whole window: paint a dim scrim and consume input so
                // nothing underneath is interactable.
                let resp = ui.allocate_rect(screen, egui::Sense::click_and_drag());
                ui.painter().rect_filled(
                    screen,
                    egui::CornerRadius::ZERO,
                    egui::Color32::from_black_alpha(160),
                );
                // Centered card.
                let painter = ui.painter();
                let card_w = 320.0_f32.min(screen.width() - 40.0);
                let card_h = 110.0;
                let card =
                    egui::Rect::from_center_size(screen.center(), egui::vec2(card_w, card_h));
                painter.rect_filled(
                    card,
                    egui::CornerRadius::same(10),
                    crate::settings::tinted_gray(32),
                );
                painter.rect_stroke(
                    card,
                    egui::CornerRadius::same(10),
                    egui::Stroke::new(1.0_f32, crate::settings::tinted_gray(70)),
                    egui::StrokeKind::Inside,
                );
                // Spinner + text laid out inside the card.
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(card.shrink(16.0))
                        .layout(egui::Layout::top_down(egui::Align::Center)),
                );
                child.add_space(4.0);
                child.add(egui::Spinner::new().size(22.0));
                child.add_space(8.0);
                child.label(egui::RichText::new(&progress.label).strong());
                if let Some(detail) = &progress.detail {
                    child.label(
                        egui::RichText::new(detail)
                            .small()
                            .color(crate::settings::tinted_gray(170)),
                    );
                }
                // Keep the spinner animating while visible.
                ui.ctx().request_repaint();
                let _ = resp;
            });
    }

    /// The "Reinstall HIDMaestro drivers" confirm dialog. On confirm, collects
    /// the HIDMaestro virtual devices currently on any canvas, removes them from
    /// the pool, and enqueues a `Reinstall` op carrying them (the worker drops
    /// them off-thread, reinstalls, and rebuilds them).
    fn draw_reinstall_confirm(&mut self, ctx: &egui::Context) {
        if !self.reinstall_confirm_open {
            return;
        }
        let mut do_reinstall = false;
        let mut cancel = false;
        egui::Window::new("Reinstall HIDMaestro drivers")
            .id(egui::Id::new("reinstall_hm_confirm"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(
                    "This removes and reinstalls the HIDMaestro driver, then re-deploys the \
                     virtual controllers on your canvas.",
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "Virtual controllers disconnect briefly — a running game may lose input \
                         for a few seconds. You'll be prompted for admin once.",
                    )
                    .small()
                    .color(crate::settings::tinted_gray(170)),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Reinstall").clicked() {
                        do_reinstall = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if do_reinstall {
            self.reinstall_confirm_open = false;
            self.start_driver_reinstall();
        } else if cancel {
            self.reinstall_confirm_open = false;
        }
    }

    /// Collect the HIDMaestro virtual devices on every open canvas, pull them out
    /// of the shared pool, and enqueue a `Reinstall` op. The worker tears them
    /// down, reinstalls the driver, and rebuilds them; results land back through
    /// `drain_device_op_results`.
    fn start_driver_reinstall(&mut self) {
        // All HIDMaestro device ids referenced anywhere (dedup).
        let mut device_ids: Vec<String> = Vec::new();
        for tab in &self.tabs {
            for id in snarl_virtual_device_ids(&tab.canvas.snarl) {
                if id.starts_with("virtual.hm.") && !device_ids.contains(&id) {
                    device_ids.push(id);
                }
            }
        }
        // Remove those devices from the pool now (so the I/O thread stops driving
        // them) and move them into the op for off-thread teardown.
        let current: Vec<Box<dyn VirtualDevice>> = {
            let mut pool = self.shared_virtual_devices.lock().unwrap();
            let mut taken = Vec::new();
            let mut i = 0;
            while i < pool.len() {
                if device_ids.iter().any(|id| id == pool[i].id()) {
                    taken.push(pool.remove(i));
                } else {
                    i += 1;
                }
            }
            taken
        };
        for id in &device_ids {
            self.pending_device_ids.insert(id.clone());
            self.failed_device_ids.remove(id); // give them a fresh chance
        }
        let _ = self
            .device_ops
            .tx
            .send(crate::device_ops::DeviceOp::Reinstall {
                device_ids,
                current,
            });
    }

    /// The "Uninstall HIDMaestro drivers" confirm dialog. On confirm, tears down
    /// every HIDMaestro virtual device and removes the driver package — gamepads
    /// stop working until reinstalled.
    fn draw_uninstall_confirm(&mut self, ctx: &egui::Context) {
        if !self.uninstall_confirm_open {
            return;
        }
        let mut do_uninstall = false;
        let mut cancel = false;
        egui::Window::new("Uninstall HIDMaestro drivers")
            .id(egui::Id::new("uninstall_hm_confirm"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(
                    "This removes the HIDMaestro driver and all of its virtual controllers \
                     (DualShock 4 / DualSense / Xbox 360).",
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "Those controllers will stop working until you add one again (which \
                         reinstalls the driver). You'll be prompted for admin once.",
                    )
                    .small()
                    .color(crate::settings::tinted_gray(170)),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Uninstall").clicked() {
                        do_uninstall = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if do_uninstall {
            self.uninstall_confirm_open = false;
            self.start_driver_uninstall();
        } else if cancel {
            self.uninstall_confirm_open = false;
        }
    }

    /// Collect the HIDMaestro virtual devices on every open canvas, pull them out
    /// of the shared pool, and enqueue an `Uninstall` op. The worker tears them
    /// down then removes the driver package; nothing is rebuilt.
    fn start_driver_uninstall(&mut self) {
        let mut device_ids: Vec<String> = Vec::new();
        for tab in &self.tabs {
            for id in snarl_virtual_device_ids(&tab.canvas.snarl) {
                if id.starts_with("virtual.hm.") && !device_ids.contains(&id) {
                    device_ids.push(id);
                }
            }
        }
        // Remove them from the pool now and move them into the op for off-thread
        // teardown (their Drop releases the device nodes before driver removal).
        let current: Vec<Box<dyn VirtualDevice>> = {
            let mut pool = self.shared_virtual_devices.lock().unwrap();
            let mut taken = Vec::new();
            let mut i = 0;
            while i < pool.len() {
                if device_ids.iter().any(|id| id == pool[i].id()) {
                    taken.push(pool.remove(i));
                } else {
                    i += 1;
                }
            }
            taken
        };
        // These ids are intentionally NOT marked pending — we are NOT rebuilding
        // them. They stay as canvas nodes (showing "installs driver" again) so the
        // user can re-add later.
        for id in &device_ids {
            self.pending_device_ids.remove(id);
        }
        let _ = self
            .device_ops
            .tx
            .send(crate::device_ops::DeviceOp::Uninstall { current });
    }

    /// Flip the always-on-top pin state. Sends the matching `WindowLevel`
    /// viewport command, persists to settings, and runs the optional focus
    /// flip-flop:
    ///   * On pin-on: capture the previous foreground HWND (if any) so we
    ///     can restore it on pin-off. After applying always-on-top the
    ///     window itself is now foreground — but it took a frame to get
    ///     there, so we read the foreground BEFORE the command lands.
    ///   * On pin-off: bring the previously-captured HWND back to the
    ///     front (best-effort — Windows may block this if too much time
    ///     has passed; see `process_list::bring_hwnd_to_front`).
    fn toggle_pin(&mut self, ctx: &egui::Context) {
        let new_state = !self.settings.pin_active;
        // Pinned while minimized: it comes back up now (below) and goes back
        // down when unpinned.
        let minimized = ctx.input(|i| i.viewport().minimized) == Some(true);
        if new_state {
            self.pin_restore_minimized = minimized;
        } else if std::mem::take(&mut self.pin_restore_minimized) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        if new_state && self.settings.focus_flip_flop {
            // Use the continuously-tracked last-external HWND rather than
            // a fresh `foreground_hwnd()` call: by the time the user
            // clicks the pin button (or the hotkey thread sets the toggle
            // flag and we get scheduled), FlexInput itself is usually
            // foreground, so a fresh read would return None.
            self.pin_prev_foreground_hwnd = self.pin_last_external_hwnd;
        }
        self.settings.pin_active = new_state;
        self.settings_dirty = true;
        let level = if new_state {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
        #[cfg(target_os = "linux")]
        crate::kwin::pin_main_window(new_state);
        // Pin-on: AlwaysOnTop raises z-order but does NOT activate the
        // window, so Windows can leave us topmost-but-unfocused — keyboard
        // input and gamepad-nav focus paths then misbehave (the window is
        // pinned and on top yet acts unfocused). Activate ourselves so the
        // OS actually reports focus. (bring_hwnd_to_front also re-raises
        // z-order, harmless while we're already topmost.)
        if new_state {
            if let Some(hwnd) = self.self_hwnd {
                let _ = crate::process_list::bring_hwnd_to_front(hwnd);
            }
            // bring_hwnd_to_front restores a minimized window on Windows; the
            // viewport commands do elsewhere, where the OS reports it (X11).
            #[cfg(not(windows))]
            if minimized {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        // Pin-off: drop our topmost synchronously via Win32. eframe
        // defers the `WindowLevel::Normal` command into winit's event
        // loop, so if we relied on it alone we'd still be in the
        // topmost band when bring_hwnd_to_front runs. Direct
        // SetWindowPos(self, HWND_NOTOPMOST) takes effect immediately.
        if !new_state {
            if let Some(hwnd) = self.self_hwnd {
                crate::process_list::drop_topmost(hwnd);
            }
            // Because pin-ON now actively makes FlexInput the foreground
            // window (see above), clearing topmost is not enough to drop us
            // from the front on pin-OFF: Windows keeps the active window
            // visually frontmost until some other window is activated, so
            // we'd stay stuck on top until the user clicked away and back.
            // We must therefore yield foreground to another window.
            //
            //  * flip-flop ON  → return focus to the specific window that was
            //    foreground when we pinned (the tweak-and-resume workflow).
            //  * flip-flop OFF → hand foreground to the last external window
            //    we saw so we fall out of the front naturally.
            //
            // Crucially this is DEFERRED, not done inline: eframe processes
            // the `WindowLevel::Normal` command above in winit *after* this
            // frame, and that re-activates us — doing the handoff now would
            // be immediately undone (target app blinks forward, FlexInput
            // snaps back). We stash the target and re-assert it over the next
            // few frames in `update()` once the level change has settled.
            let yield_to = if self.settings.focus_flip_flop {
                self.pin_prev_foreground_hwnd.take()
            } else {
                self.pin_last_external_hwnd
            };
            // hwnd 0 sentinel = no specific target; yield to whatever's below.
            self.pin_pending_yield = Some((yield_to.unwrap_or(0), 5));
        }
    }

    /// Unpin without `toggle_pin`'s foreground handoff or re-minimize, for
    /// when something else decides the foreground: Alt+Tab, or a window we
    /// opened that the pin would cover (see `main_pin`). Clears the level and
    /// the topmost band; nothing while unpinned. `tell_winit` false skips the
    /// level command, for when `main_pin` already dropped it on X11.
    fn unpin_quietly(&mut self, ctx: &egui::Context, tell_winit: bool) {
        if !self.settings.pin_active {
            return;
        }
        self.settings.pin_active = false;
        self.settings_dirty = true;
        self.pin_restore_minimized = false;
        if tell_winit {
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::Normal,
            ));
        }
        if let Some(hwnd) = self.self_hwnd {
            crate::process_list::drop_topmost(hwnd);
        }
        #[cfg(target_os = "linux")]
        crate::kwin::pin_main_window(false);
    }

    /// Toggle our pseudo-maximize state. Avoids the WS_POPUP overshoot
    /// (~7-8 px gap on the taskbar edge of vertical-taskbar setups) by
    /// fitting the outer rect to the monitor work area directly instead
    /// of calling `ViewportCommand::Maximized`. The OS therefore never
    /// thinks we're maximized; we manage the toggle ourselves.
    // (Removed: pseudo_maximize. We now use the OS `Maximized` viewport
    // command, which gives correct native behavior — Aero Snap, drag-
    // from-top, restore on drag-from-titlebar — at the cost of a 7-8 px
    // overshoot on the taskbar edge for borderless windows. That can
    // be fixed properly later by subclassing the window proc and
    // handling WM_GETMINMAXINFO to clamp to work area.)

    /// Device ids in `self.devices` that are FlexInput's OWN virtual output
    /// pads looping back through the OS as physical gamepads. These must be
    /// excluded from UI navigation (driving the UI from a device that mirrors
    /// our own output would create a feedback loop / double inputs). Uses the
    /// same reverse-walk match as the physical-list filter: for each virtual we
    /// emit, mark the *last* gilrs entry of that ControllerKind as ours (gilrs
    /// lists in plug order, so a real pad plugged before our virtual stays
    /// real). Returns ids regardless of the `show_own_virtuals_as_physical`
    /// setting — the exclusion applies whenever such a device is visible.
    fn own_virtual_device_ids(&self) -> std::collections::HashSet<String> {
        use std::collections::{HashMap, HashSet};
        let mut owned: HashSet<String> = HashSet::new();

        // Tier 1 — HIDMaestro (PS-family) pads are tagged with a `v`-prefixed
        // gilrs instance (`gilrs:dualsense:v0`) by the path-based classifier in
        // the devices backend. Identify them directly: no plug-order guessing,
        // and a real same-VID/PID controller is never mistaken for ours.
        for d in &self.devices {
            if is_own_virtual_gilrs_id(&d.id) {
                owned.insert(d.id.clone());
            }
        }

        // Tier 2 — ViGEmBus pads (`virtual.xinput`, `virtual.ds4`) have NO HID
        // instance path (they're bus-enumerated XUSB/DS4 targets), so the path
        // classifier can't see them. Fall back to the pool-count match the app
        // used before the classifier existed: for each ViGEm kind in our shared
        // pool, mark that many physical devices of the matching kind as ours,
        // walking from the end (virtuals enumerate after reals). Scoped to ViGEm
        // kinds and skips anything Tier 1 already claimed, so it never disturbs
        // the robust PS-family decision.
        let mut to_skip: HashMap<flexinput_devices::ControllerKind, usize> = HashMap::new();
        {
            let pool = self.shared_virtual_devices.lock().unwrap();
            for d in pool.iter() {
                let kind = match flexinput_virtual::kind_prefix(d.id()).as_str() {
                    "virtual.xinput" => Some(flexinput_devices::ControllerKind::XInput),
                    "virtual.ds4" => Some(flexinput_devices::ControllerKind::DualShock4),
                    _ => None, // virtual.hm.* handled by Tier 1
                };
                if let Some(k) = kind {
                    *to_skip.entry(k).or_insert(0) += 1;
                }
            }
        }
        for (k, n) in to_skip.iter() {
            let mut remaining = *n;
            for i in (0..self.devices.len()).rev() {
                if remaining == 0 {
                    break;
                }
                let d = &self.devices[i];
                if d.kind == *k && !owned.contains(&d.id) {
                    owned.insert(d.id.clone());
                    remaining -= 1;
                }
            }
        }
        owned
    }
}

// ── Config overlay input block ────────────────────────────────────────────────

/// Whether the config overlay suppresses a physical device's pin from the game
/// this frame. Three layers answer, in order:
///
/// * not a physical input device → the overlay never blocks it (a virtual pad's
///   own pins ride the bus under the same names);
/// * a pad pin the overlay is navigating with — the d-pad, the face buttons, the
///   bumpers, the stick driving the editor, and the stick driving its cursor
///   (`nav::config::nav_reserved_pins`) → suppressed whatever the pin passes;
/// * the focused tweak-pin's passthrough set: the pins it names pass, the rest of
///   that device stays blocked, and any other device is fully blocked.
///
/// The empty set is the sharp edge, and was the bug. It used to mean "the whole
/// device passes", which is how a pad's right stick kept driving the game's
/// mouse with the overlay up: a pin fed off the AutoMap bus resolves to no
/// specific pins, so all of the pad was let through — the cursor's stick among
/// it. For a pad an empty set now passes NOTHING: a tweak is felt on the pins the
/// resolver can name, and a setting that cannot say what it feeds is not felt on
/// the pad at all. Only a running Real World Calibration sweep keeps the
/// whole-pad reading, since the pad's stick and turn are what it measures, in
/// the game. A non-pad device (a keyboard, a mouse) keeps the old reading.
pub(crate) fn config_blocks_pin(
    passthrough: Option<&(String, Vec<String>)>,
    dev: &str,
    pin: &str,
    reserved: &[&'static str],
    physical: bool,
    pad: bool,
    sweep: bool,
) -> bool {
    if !physical {
        return false;
    }
    if pad && reserved.contains(&pin) {
        return true;
    }
    match passthrough {
        Some((pdev, pins)) if pdev == dev => {
            if pins.is_empty() {
                // Nothing was resolved: the pad passes nothing, the sweep passes all.
                pad && !sweep
            } else {
                !pins.iter().any(|p| p == pin)
            }
        }
        // No focused pin, or a device it doesn't read: fully blocked.
        _ => true,
    }
}

/// A stick pin's whole group, by name: the Vec2 and its two axes. A source-block
/// zeroes exactly the names it is handed, and a patch reads a stick EITHER way —
/// an SDL pad reports the axes and `device.source` pairs them into the Vec2,
/// while a gilrs pad reports both — so blocking one name of a stick has to block
/// all three. Half a stick is what a patch shows as an axis that sticks, and what
/// a mouse mapping keeps driving off the axis nobody blocked. Non-stick pins
/// answer with nothing: a trigger, a button, a gyro axis is itself.
pub(crate) fn stick_group_siblings(pin: &str) -> &'static [&'static str] {
    const LS: [&str; 3] = ["left_stick", "left_stick_x", "left_stick_y"];
    const RS: [&str; 3] = ["right_stick", "right_stick_x", "right_stick_y"];
    match pin {
        "left_stick" | "left_stick_x" | "left_stick_y" => &LS,
        "right_stick" | "right_stick_x" | "right_stick_y" => &RS,
        _ => &[],
    }
}

#[cfg(test)]
mod config_passthrough_tests {
    use super::{config_blocks_pin, stick_group_siblings};

    const PAD: &str = "gilrs:Xbox 360 Gamepad";
    const KB: &str = "kbm:Keyboard";
    const VIRT: &str = "vdevice:FlexInput Pad";

    fn pp(pins: &[&str]) -> Option<(String, Vec<String>)> {
        Some((
            PAD.to_string(),
            pins.iter().map(|p| p.to_string()).collect(),
        ))
    }

    /// The reported leak: a patch that routes the right stick to a mouse, and a
    /// focused pin fed off the AutoMap bus, which resolves to no specific pins.
    /// The old reading passed the whole pad, pointer's stick included.
    #[test]
    fn an_unresolved_pad_set_passes_nothing_of_the_pad() {
        let none = pp(&[]);
        for pin in [
            "right_stick", "right_stick_x", "right_stick_y", "left_stick", "left_trigger",
            "gyro_x", "gyro_y", "accel_z", "btn_south", "dpad_up",
        ] {
            assert!(
                config_blocks_pin(none.as_ref(), PAD, pin, &[], true, true, false),
                "{pin} reaches the game while nothing was resolved",
            );
        }
    }

    /// A tweak is felt exactly on the pins the resolver named: a pin fed by the
    /// right stick lets the right stick through — that is the setting "related to
    /// RS mapping" — and keeps the rest of the pad back.
    #[test]
    fn a_resolved_set_passes_only_its_own_pins() {
        let rs = pp(&["right_stick", "right_stick_x", "right_stick_y"]);
        for pin in ["right_stick", "right_stick_x", "right_stick_y"] {
            assert!(
                !config_blocks_pin(rs.as_ref(), PAD, pin, &[], true, true, false),
                "{pin} is the tweak: it passes",
            );
        }
        for pin in ["left_stick", "gyro_y", "btn_north"] {
            assert!(config_blocks_pin(rs.as_ref(), PAD, pin, &[], true, true, false), "{pin} leaks");
        }
        // And a device the focused pin does not read is fully blocked, whatever
        // it is: a second pad's stick has nothing to do with this tweak.
        assert!(config_blocks_pin(rs.as_ref(), "gilrs:Second Pad", "right_stick", &[], true, true, false));
    }

    /// Navigation wins over passthrough: the stick driving the overlay's cursor,
    /// and the buttons driving it, are kept back even inside a set that passes
    /// them — the cursor and the game's aim cannot be the same stick.
    #[test]
    fn a_navigating_pad_keeps_its_own_inputs_back() {
        let both = pp(&["right_stick", "right_stick_x", "right_stick_y", "btn_south"]);
        let reserved: &[&str] = &["right_stick", "right_stick_x", "right_stick_y", "btn_south"];
        assert!(config_blocks_pin(both.as_ref(), PAD, "right_stick", reserved, true, true, false));
        assert!(config_blocks_pin(both.as_ref(), PAD, "btn_south", reserved, true, true, false));
        assert!(
            !config_blocks_pin(both.as_ref(), PAD, "right_stick", &[], true, true, false),
            "with the pad not navigating, the felt stick passes: that is the passthrough's point"
        );
    }

    /// A Real World Calibration sweep measures the pad's stick and turn in the
    /// game, so an unresolved set keeps reading the whole pad for it. Its Finish
    /// and Cancel are the overlay's, and are reserved as such.
    #[test]
    fn a_calibration_sweep_still_reads_the_pad_it_measures() {
        let none = pp(&[]);
        let reserved: &[&str] = &["btn_south", "btn_east"];
        for pin in ["right_stick", "gyro_y", "accel_x", "left_stick"] {
            assert!(
                !config_blocks_pin(none.as_ref(), PAD, pin, reserved, true, true, true),
                "{pin} must reach the game during a sweep",
            );
        }
        assert!(config_blocks_pin(none.as_ref(), PAD, "btn_south", reserved, true, true, true));
        assert!(config_blocks_pin(none.as_ref(), PAD, "btn_east", reserved, true, true, true));
    }

    /// No focused pin at all: the overlay is fully blocked. And the overlay is
    /// never the business of a device that is not a physical input — a virtual
    /// pad publishes the same pin names as its own source, and blocking those
    /// would silence the patch.
    #[test]
    fn an_overlay_without_a_focused_pin_blocks_everything_physical() {
        assert!(config_blocks_pin(None, PAD, "right_stick", &[], true, true, false));
        assert!(config_blocks_pin(None, KB, "key_w", &[], true, false, false));
        assert!(
            !config_blocks_pin(None, VIRT, "right_stick", &[], false, false, false),
            "a virtual device's pins are the patch's own output"
        );
        // A keyboard keeps the old whole-device reading when nothing resolves: the
        // tightening is about a pad's sticks, not about every device on the bus.
        assert!(!config_blocks_pin(
            Some((KB.to_string(), vec![])).as_ref(),
            KB,
            "key_w",
            &[],
            true,
            false,
            false,
        ));
    }

    /// A blocked stick is blocked as a GROUP. An SDL pad reports the axes and
    /// `device.source` pairs them into the Vec2, so zeroing `right_stick` alone
    /// leaves a mouse mapping running on `right_stick_y` — and a stick that is
    /// half blocked is an axis that sticks.
    #[test]
    fn a_blocked_stick_takes_its_axes_and_its_pair_with_it() {
        for name in ["right_stick", "right_stick_x", "right_stick_y"] {
            assert_eq!(
                stick_group_siblings(name),
                &["right_stick", "right_stick_x", "right_stick_y"],
                "{name} blocks the whole right stick",
            );
        }
        for name in ["left_stick", "left_stick_x", "left_stick_y"] {
            assert_eq!(stick_group_siblings(name).len(), 3, "{name} blocks the whole left stick");
        }
        // The left group never drags the right one in: a right stick the focused
        // pin legitimately passes stays felt while the left one is the overlay's.
        assert!(!stick_group_siblings("left_stick").contains(&"right_stick"));
        assert!(stick_group_siblings("gyro_y").is_empty(), "a gyro axis is itself");
        assert!(stick_group_siblings("left_trigger").is_empty(), "so is a trigger");
        assert!(stick_group_siblings("btn_south").is_empty(), "and a button");
    }
}

// ── Display node history update ───────────────────────────────────────────────

const HISTORY_LEN: usize = 20000;

#[cfg(test)]
mod macro_ordering_tests {
    use super::*;

    fn bare_node(module_id: &str) -> NodeData {
        NodeData {
            module_id: module_id.to_string(),
            display_name: module_id.to_string(),
            category: String::new(),
            inputs: vec![],
            outputs: vec![],
            params: HashMap::new(),
            subpatch: None,
            extra: Default::default(),
        }
    }

    // A Macro node has no wired inputs (in-degree 0), so without the explicit
    // publisher → macro edges the topo sort would evaluate it BEFORE the
    // Remapper that publishes its values — one tick of stale macro state.
    // Insertion order deliberately puts the macro node first to prove the
    // edge, not luck, produces the ordering. The sub-patch variant guards the
    // recursive containment scan on both sides.
    #[test]
    fn macro_nodes_evaluate_after_mapping_publishers() {
        let mut snarl: Snarl<NodeData> = Snarl::new();
        let mut mac = bare_node("module.macro");
        mac.outputs = vec![PinDescriptor::new("Ping", SignalType::Bool)];
        mac.params.insert(
            "output_pin_ids".into(),
            serde_json::json!(["macro:aabbccdd"]),
        );
        snarl.insert_node(egui::pos2(0.0, 0.0), mac);
        snarl.insert_node(egui::pos2(100.0, 0.0), bare_node("module.remapper"));

        let (graph, _) = build_processing_graph(&snarl, Default::default());
        let pos = |mid: &str| graph.nodes.iter().position(|s| s.module_id == mid).unwrap();
        assert!(
            pos("module.remapper") < pos("module.macro"),
            "remapper must evaluate before the macro node it feeds"
        );

        // Same guarantee when the macro node lives inside a sub-patch.
        let mut snarl: Snarl<NodeData> = Snarl::new();
        let mut sp_node = bare_node("subpatch");
        let mut sp = UiSubPatch::default();
        sp.snarl
            .insert_node(egui::pos2(0.0, 0.0), bare_node("module.macro"));
        sp_node.subpatch = Some(Box::new(sp));
        snarl.insert_node(egui::pos2(0.0, 0.0), sp_node);
        snarl.insert_node(egui::pos2(100.0, 0.0), bare_node("processing.gyro_3dof"));

        let (graph, _) = build_processing_graph(&snarl, Default::default());
        let pos = |mid: &str| graph.nodes.iter().position(|s| s.module_id == mid).unwrap();
        assert!(
            pos("processing.gyro_3dof") < pos("subpatch"),
            "lean publisher must evaluate before the sub-patch holding a macro node"
        );
    }
}
