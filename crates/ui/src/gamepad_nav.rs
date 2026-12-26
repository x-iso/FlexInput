//! Gamepad-driven UI navigation (Easy mode).
//!
//! When a physical gamepad has "UI navigation" enabled AND FlexInput holds
//! window focus, the controller drives FlexInput's own UI instead of (or in
//! addition to being suppressed from) the patch it normally maps. The
//! per-frame driver lives in `app.rs::run_gamepad_nav`; this module owns the
//! navigation *state* plus the pure helpers it leans on (input snapshot +
//! edge detection, spatial neighbour-finding).
//!
//! Output suppression is NOT here — it reuses the I/O thread's existing
//! `io_bypass` gate via a shared `ui_nav_suppress` atomic set in `update()`.
//!
//! Pin ids come from `flexinput_devices::gamepad` (verified): buttons
//! `btn_south/east/west/north`, `btn_lb/rb`, `btn_ls/rs`,
//! `btn_start/back`, `dpad_up/down/left/right`; sticks `left_stick` /
//! `right_stick` (Vec2); triggers `left_trigger` / `right_trigger` (Float).
//! Gyro is `gyro_y` (pitch) / `gyro_z` (yaw) per the gilrs backend.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use eframe::egui;
use flexinput_core::Signal;

use crate::canvas::node::LayoutItem;

/// Cardinal navigation direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavDir {
    Up,
    Down,
    Left,
    Right,
}

/// Which global shortcut a gamepad chord-capture is binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChordTarget {
    SeeThrough,
    Panic,
    Overlay,
    Pin,
    ConfigOverlay,
    /// The phase tuner over the game (`phase_overlay`).
    PhaseOverlay,
    /// The mappings preview over the pad (`mapping_overlay`).
    MappingsOverlay,
    /// The previous / next patch tab (default Home + LB / RB).
    PrevTab,
    NextTab,
    /// The previous / next tab of the layout showing (default LB / RB): read by FlexInput's
    /// own gamepad navigation, not the background watcher.
    LayoutTabPrev,
    LayoutTabNext,
}

impl ChordTarget {
    /// Read by FlexInput's own gamepad navigation rather than the background watcher: any
    /// one or more of the navigation buttons, on press - no press mode, no time gap.
    pub fn in_app(self) -> bool {
        matches!(self, ChordTarget::LayoutTabPrev | ChordTarget::LayoutTabNext)
    }
}

/// Whether `combo` (navigation buttons) went down this frame: all held, one of them just
/// pressed. False for an empty or unassigned one.
pub fn combo_rising(nav: &NavInput, combo: Option<&[String]>) -> bool {
    let Some(c) = combo.filter(|c| !c.is_empty()) else { return false };
    c.iter().all(|p| nav.pressed.contains(p)) && c.iter().any(|p| nav.is_rising(p))
}

/// Per-shortcut edge/timing state carried between frames by `chord_fire`.
#[derive(Clone, Debug, Default)]
pub struct ChordFireState {
    /// Were all the combo's buttons held last frame? (Rising-edge tracker.)
    pub down: bool,
    /// When the combo was first fully held (for `long`).
    pressed_at: Option<Instant>,
    /// When the last tap fired (for `double`).
    last_tap_at: Option<Instant>,
    /// Latch so `long` fires once per hold, not every frame past the threshold.
    fired_this_hold: bool,
}

impl ChordFireState {
    /// Give the current hold away: a `long` press can no longer fire from it,
    /// and it doesn't count as the first tap of a `double`. Used when a larger
    /// shortcut built on this combo claims the press.
    pub fn cancel_hold(&mut self) {
        self.fired_this_hold = true;
        self.last_tap_at = None;
    }
}

/// Decide whether a shortcut chord should fire this frame.
///
/// `held` = every button in the chord is currently pressed. `mode` selects the
/// firing condition, mirroring the remapper cards' discrete modes:
///  * `"down"` (default) — fire on the press edge (all-held rising edge).
///  * `"long"` — fire once after the combo is held for `gap_ms`.
///  * `"double"` — fire on a second press within `gap_ms` of the first.
///
/// `st` carries the timing/edge state between calls. Returns true exactly on
/// the frame the shortcut should toggle.
pub fn chord_fire(st: &mut ChordFireState, held: bool, mode: &str,
    gap_ms: f32, now: Instant) -> bool
{
    let gap = std::time::Duration::from_millis(gap_ms.max(1.0) as u64);
    let rising = held && !st.down;
    let falling = !held && st.down;
    let mut fired = false;
    match mode {
        "long" => {
            if rising { st.pressed_at = Some(now); st.fired_this_hold = false; }
            if held && !st.fired_this_hold {
                if let Some(t) = st.pressed_at {
                    if now.duration_since(t) >= gap {
                        fired = true;
                        st.fired_this_hold = true;
                    }
                }
            }
            if falling { st.pressed_at = None; st.fired_this_hold = false; }
        }
        "double" => {
            if rising {
                let is_double = st.last_tap_at
                    .map(|t| now.duration_since(t) < gap)
                    .unwrap_or(false);
                if is_double { fired = true; st.last_tap_at = None; }
                else { st.last_tap_at = Some(now); }
            }
        }
        // "down" and any unknown mode.
        _ => { if rising { fired = true; } }
    }
    st.down = held;
    fired
}

/// The discrete press modes offered for gamepad shortcut chords, as
/// `(value, glyph, label)`. A subset of the remapper card modes — the
/// analog/turbo/edge variants don't apply to a one-shot toggle.
pub const SHORTCUT_PRESS_MODES: &[(&str, &str, &str)] = &[
    ("down",   "↓", "On press"),
    ("long",   "⇓", "Long press"),
    ("double", "↡", "Double tap"),
];

/// Human label for a shortcut press-mode value (for the button face/tooltip).
pub fn shortcut_press_mode_label(mode: &str) -> &'static str {
    SHORTCUT_PRESS_MODES.iter()
        .find(|(v, _, _)| *v == mode)
        .map(|(_, _, l)| *l)
        .unwrap_or("On press")
}

/// Glyph for a shortcut press-mode value.
pub fn shortcut_press_mode_glyph(mode: &str) -> &'static str {
    SHORTCUT_PRESS_MODES.iter()
        .find(|(v, _, _)| *v == mode)
        .map(|(_, g, _)| *g)
        .unwrap_or("↓")
}

/// How long South is held on a mapping card in `RemapScroll` to pick it up
/// and move it (`EditLevel::RemapMove`) rather than enter it, ms.
pub const CARD_MOVE_HOLD_MS: u128 = 400;

/// A South press on a focused mapping card, watched for a tap or a hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardSouthHold {
    /// The card it went down on.
    pub card: usize,
    /// When it went down.
    pub since: Instant,
    /// The last frame it was watched. A hold counts only while watched without
    /// a break, so one begun before the widget was left can't fire on return.
    pub seen: Instant,
}

/// What South does to the focused card this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardSouth {
    /// Nothing yet (or nothing at all).
    Wait,
    /// Let go before the hold time: enter the card.
    Enter,
    /// Held the hold time: pick the card up to move it.
    PickUp,
}

/// Decide South on focused card `card` this frame: let go before
/// [`CARD_MOVE_HOLD_MS`] it enters the card, held that long it picks the card
/// up — where cards can move (`can_move`); where they can't, a hold is just a
/// slow tap. `released` is South's falling edge this frame. Returns what to do
/// and the press to keep watching.
pub fn card_south_step(
    hold: Option<CardSouthHold>,
    card: usize,
    rising: bool,
    held: bool,
    released: bool,
    can_move: bool,
    now: Instant,
) -> (CardSouth, Option<CardSouthHold>) {
    let hold = if rising { Some(CardSouthHold { card, since: now, seen: now }) } else { hold };
    // Only on the card it began on (focus moving away drops it), and only
    // watched without a break.
    let Some(h) = hold.filter(|h| h.card == card && now.saturating_duration_since(h.seen).as_millis() < 250) else {
        return (CardSouth::Wait, None);
    };
    if held {
        if can_move && now.saturating_duration_since(h.since).as_millis() >= CARD_MOVE_HOLD_MS {
            return (CardSouth::PickUp, None);
        }
        return (CardSouth::Wait, Some(CardSouthHold { seen: now, ..h }));
    }
    (if released { CardSouth::Enter } else { CardSouth::Wait }, None)
}

/// Selection model levels.
/// - `Widget`: moving the selection between sub-patch widgets.
/// - `Editing`: editing a scalar/dropdown widget's value.
/// - `CurveDots`: inside a response curve; dpad/LS highlights a dot, RT/LT
///   add/remove dots, South enters `CurveDot`.
/// - `CurveDot`: moving the highlighted dot in X/Y; hold-North edits curvature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EditLevel {
    #[default]
    Widget,
    Editing,
    CurveDots,
    CurveDot,
    /// Inside a remapper-family widget (Remapper / Map Action / Combiner / gyro
    /// Lean section): up/down moves the selected mapping card, North resets /
    /// West deletes the selected card, North-on-empty arms capture (Learn),
    /// LT/RT cycle the filter, South enters the card (`RemapCard`), East exits.
    RemapScroll,
    /// Inside a single entered mapping card: left/right move between header
    /// fields (press-mode / time-gap / hold / turbo, skipping grayed-out),
    /// up/down (or South) edit the focused field, East exits to `RemapScroll`.
    RemapCard,
    /// A mapping card picked up to reorder it (hold South on it in
    /// `RemapScroll`): up/down move it through the list, South puts it down
    /// and enters it (`RemapCard`), East puts it down (`RemapScroll`). The card
    /// is `remap_card`; the move is one undo step.
    RemapMove,
    /// Inside a Touch Zones pad (the pinned "field" element): left/right cycles
    /// the selected COLUMN divider, up/down the ROW divider; South grabs the
    /// focused line (→ `TzGrab`), North recenters it, West removes it (mapping
    /// mode only), LT/RT add an adjacent line (mapping only), LB/RB switch the
    /// focused pad (split mode), East exits to `Widget`.
    TzLines,
    /// A Touch Zones divider is grabbed: dpad/LS along its perpendicular axis
    /// moves it, North recenters, South/East release back to `TzLines`.
    TzGrab,
    /// Inside the Touch Zones mapping CARDS widget: left/right (or LB/RB) cycles
    /// the selected zone; South advances the Learn→Assign→Add flow (idle: Learn;
    /// captured w/o output: open the Assign picker; captured w/ output: Add the
    /// mapping); North toggles gamepad-learn; West cancels a capture; East exits.
    TzCards,
}

/// What activating a left-panel (I/O panel) nav target does. Published by
/// `io_panel` each frame alongside the target's screen rect; the nav driver
/// hit-tests the cursor against these and dispatches the matching action.
///
/// Param-bearing variants carry the value range + step so the driver can edit
/// them without re-deriving the slider's bounds.
#[derive(Clone, Debug)]
pub enum LeftNavAction {
    /// Make this physical device the active input source (card click).
    SelectInput { device_id: String },
    /// Move this active input device to the preset's next AutoMap port,
    /// swapping with whichever device held it (the card's Port row).
    CycleInputPort { device_id: String },
    /// Toggle a virtual output sink on/off by kind prefix.
    ToggleOutput { kind: String },
    /// Cycle the single gamepad output card to the next model (Xbox 360 → DS4 →
    /// DualSense → None → …). One nav target for the whole selector card.
    CycleGamepadOutput,
    /// Adjust a numeric param on a node (slider/drag-value): deadzone,
    /// gyro_multiplier, or mouse_speed. `(lo, hi, step)` bound the edit.
    AdjustParam {
        node: egui_snarl::NodeId,
        key: String,
        lo: f32,
        hi: f32,
        step: f32,
        default: f32,
        log: bool,
    },
    /// Toggle a bool param on a node (digital-triggers checkbox).
    ToggleParam { node: egui_snarl::NodeId, key: String },
}

/// One navigable left-panel element: its screen rect + what activating it does.
#[derive(Clone, Debug)]
pub struct LeftNavTarget {
    /// Where the layout put it. For a card scrolled out of the input list that
    /// is outside the list — over the output section, or above the panel.
    pub rect: egui::Rect,
    /// What it is seen through: the input list's viewport for the cards in it.
    /// Targets sharing a clip share a scroll container.
    pub clip: egui::Rect,
    pub action: LeftNavAction,
}

impl LeftNavTarget {
    /// The part on screen, for the cursor to hit and the glow to cover.
    pub fn visible_rect(&self) -> egui::Rect {
        self.rect.intersect(self.clip)
    }

    pub fn is_visible(&self) -> bool {
        self.visible_rect().is_positive()
    }
}

/// ctx-temp id under which `io_panel` publishes `(pass_nr, Vec<LeftNavTarget>)`.
pub fn left_targets_id() -> egui::Id {
    egui::Id::new("gp_nav_left_targets")
}

/// ctx-temp id under which `io_panel` publishes the `egui::LayerId` its targets
/// render in: the left-panel glow's host, so a window over the panel covers it.
pub fn left_host_id() -> egui::Id {
    egui::Id::new("gp_nav_left_host")
}

/// ctx-temp id under which the nav driver asks the input list to bring a
/// target into view: `(pass_nr, index into the published targets)`.
pub fn left_scroll_request_id() -> egui::Id {
    egui::Id::new("gp_nav_left_scroll_to")
}

/// What the Touch Zones / Virtual Menu FIELD nav currently has focused. The
/// spatial walk alternates `Border` ↔ `Zone`; `Seam` is the radial origin. The
/// `Border` case reuses `tz_field`/`tz_axis`/`tz_line`; `Zone` carries the
/// zone id (drives `sel_zone` + the divide target); `Seam` rotates the ring.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TzFocus {
    Border,
    Zone(usize),
    /// Radial origin seam — constructed by the P2/P3 walk (rotate the ring).
    #[allow(dead_code)]
    Seam,
}

/// Which half of a pinned JSM editor the pad drives.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum JsmPane {
    /// The faders. The default, because it is the one that needs no learning.
    #[default]
    Tune,
    /// The config text, walked a token at a time.
    Text,
}

impl JsmPane {
    pub fn other(self) -> JsmPane {
        match self {
            JsmPane::Tune => JsmPane::Text,
            JsmPane::Text => JsmPane::Tune,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            JsmPane::Tune => "Tune",
            JsmPane::Text => "Edit",
        }
    }
}

/// All gamepad-nav runtime state. Runtime-only — never serialized. Lives on
/// `FlexInputApp`.
pub struct GamepadNav {
    /// device_id → nav-mode enabled. Seeded lazily from
    /// `settings.gamepad_ui_nav_default` when a device is first seen.
    pub mode: HashMap<String, bool>,
    /// Presses of buttons the patch's layer chords use, waiting for release ([`ChordDefer`]).
    pub chord_defer: ChordDefer,
    /// Canonical bool-pin set asserted on the previous frame (edge detection).
    pub prev_pressed: HashSet<String>,
    /// Left-stick directional auto-repeat accumulator (in "steps").
    pub repeat_accum: f32,
    pub repeat_dir: Option<NavDir>,
    /// The 8-way direction the stick is held in where it walks a layout (the
    /// Easy body's widgets, the Choose picker's board) — see `stick_repeat`.
    pub repeat_step: Option<NavStep>,
    /// A straight D-pad press held back for [`DPAD_DIAGONAL_GRACE`], in case
    /// the direction beside it follows (`GamepadNav::dpad_step`).
    pub dpad_pending: Option<(NavStep, std::time::Instant)>,
    /// The lane each 2D walk keeps to ([`NavLane`]): the Easy body's widgets,
    /// the Choose picker's board, the config overlay's pins.
    pub easy_lane: Option<NavLane>,
    pub picker_lane: Option<NavLane>,
    pub config_lane: Option<NavLane>,
    /// The left stick has walked a field list and hasn't been back to neutral
    /// since. While set, that stick edits nothing: a thumb scrolling down a
    /// column of faders is never perfectly straight, and its sideways slop would
    /// otherwise nudge every fader it passed.
    pub stick_walk_latch: bool,
    /// Widget-level vs editing-a-widget.
    pub edit_level: EditLevel,
    /// On a module pinned whole, which of its stops the walk is on: a part its body offers
    /// (`module_part`, a graph or a row - nav treats the widget as that part while it's set),
    /// and a field in it (`module_field`) where the walk stops on the row's fields one by one.
    /// See `FlexInputApp::nav_widget_stops`.
    pub module_part: Option<String>,
    pub module_field: Option<usize>,
    /// The item those belong to - the Easy body's `selected_item`, or the config overlay's
    /// `config_index` - so a stop left over from one widget never stands for another.
    pub module_part_item: Option<usize>,
    /// When the pad last picked or moved anything: the pointer's movement only takes the
    /// layout from it a moment after (`widgets::note_pointer_activity`).
    pub last_pad_input: Option<Instant>,
    /// The nav pad that last showed fresh activity (set by `run_gamepad_nav`
    /// while any nav-enabled pad exists, cleared otherwise). Every nav pad
    /// drives the UI at once, merged; this one only supplies what can't merge:
    /// the gyro cursor, and the button glyph skin (Xbox / PlayStation / Switch)
    /// the bottom legend bar picks — which also shows only while it's set.
    pub active_dev: Option<String>,
    /// West toggles fine increments / lower stick sensitivity while editing.
    pub fine_increment: bool,
    /// Which half of a pinned JSM editor the pad is driving. LB/RB switch.
    ///
    /// The editor pin is two things at once — a config to walk with the cursor,
    /// and a strip of faders — and a pad has one dpad for both. A pane rather
    /// than a modifier because tuning and editing are separate sittings.
    pub jsm_pane: JsmPane,
    /// Where the token cursor is in the config being edited.
    pub jsm_cursor: flexinput_engine::eval::JsmCursor,
    /// Is the command list up on the editor the pad is driving?
    ///
    /// Cached by the driver each frame rather than read from egui's memory,
    /// because the legend that needs it has no context to read from — and a
    /// legend showing the editor's buttons while a list covers the editor is a
    /// legend for the wrong screen.
    pub jsm_list_open: bool,
    /// Which way the stick was last pushed to walk a number, while it is still
    /// pushed there: -1, 0 or +1.
    ///
    /// The stick is an axis, not a button, so without a latch one deflection
    /// held for a fifth of a second would run a setting off the end of its range
    /// before you could let go. Cleared when the stick comes back to centre, so
    /// one number is one push — which is what "one deflection at a time" has to
    /// mean for a value you are reading off the screen as you set it.
    pub jsm_scrub: i32,
    /// The JSM setting being tuned and the value it held before tuning started,
    /// as `(name, value)`. North restores it.
    ///
    /// Every other value widget resets to a fixed default; a JSM setting has none
    /// worth resetting to — JSM's own default for a gyro sensitivity is 0, and
    /// writing that over someone's config mid-game would be a silent edit rather
    /// than a reset. "Back to what it was before you started nudging it" is both
    /// the useful thing while tuning and a thing that cannot be wrong.
    pub jsm_baseline: Option<(String, f32)>,
    /// Pre-edit snarl snapshot, taken when entering Editing on a widget; pushed
    /// to undo as one entry when the edit gesture ends (if anything changed).
    pub edit_baseline: Option<Box<egui_snarl::Snarl<crate::canvas::NodeData>>>,
    /// Right-stick / gyro cursor overlay.
    pub cursor_pos: egui::Pos2,
    pub cursor_visible: bool,
    pub cursor_last_move: Instant,
    /// The widget's window the cursor is LOCKED inside this frame — a curve's
    /// graph, a card list's visible band, the rect of the widget being edited
    /// (`app::nav::nav_cursor`). `None` while it roams, which is what it does at
    /// the walk: the layout follows the cursor there. A host that scrolls uses
    /// this to stand aside: a cursor pinned inside a widget is paging THAT
    /// widget, and a page-scroll chasing the same edge fights it.
    pub cursor_bounds: Option<egui::Rect>,
    /// Debug builds only: the last cursor window logged, so a change of window
    /// prints one line — fleet debugging for a window assembled out of four
    /// channels (a graph, a card band, a widget rect, the screen).
    pub cursor_window_logged: Option<(egui::Rect, Option<f32>)>,
    /// Cached recoloured cursor texture (loaded once).
    pub cursor_tex: Option<egui::TextureHandle>,
    /// Start-button hold tracking (tap = preset dropdown nav, hold = Settings).
    pub start_down_at: Option<Instant>,
    pub start_hold_fired: bool,
    /// Whether the gamepad-driven preset dropdown navigation is open.
    pub preset_nav_open: bool,
    /// Index highlighted in the preset dropdown nav (into the flat preset list).
    pub preset_nav_index: usize,
    /// One-shot: set by the driver when South is pressed in preset nav, consumed
    /// by the center panel to apply the highlighted preset.
    pub preset_nav_select: bool,
    /// Directional step requested this frame for preset nav (-1 up, +1 down, 0).
    pub preset_nav_step: i32,
    /// True while the Alt+Tab window switcher is engaged (Select held).
    pub alt_tab_active: bool,
    /// Re-arm latch for right-stick → arrow-key taps inside the switcher.
    pub rs_arrow_armed: bool,
    /// Previous-frame trigger pressed state (`NavInput::lt_down`), for rising edges.
    pub prev_lt: bool,
    pub prev_rt: bool,
    /// Each nav pad's two triggers against their calibrated points, left then right
    /// (`read_nav_input_calibrated`).
    pub trig_cross: HashMap<String, [flexinput_core::automap::TriggerCrossing; 2]>,
    /// Left-panel (I/O panel) edit-in-progress: the AdjustParam target the
    /// cursor entered with South/RT. While `Some`, stick/dpad nudges the param,
    /// West toggles fine, North resets, East/LT exits. None = not editing the
    /// left panel.
    pub left_edit: Option<LeftNavAction>,
    /// LS/D-pad selection within the left I/O panel: index into the frame's
    /// published `LeftNavTarget` list (deterministic order; clamped each frame,
    /// same stability model as `preset_nav_index`). `Some` means focus lives in
    /// the left panel and LS/D-pad move between its targets; `None` means focus
    /// is on the sub-patch (or nothing). Independent of the RS/gyro cursor.
    pub left_selected: Option<usize>,
    /// The `left_selected` the input list was last asked to scroll to. The ask
    /// goes out once per selection change, so a selection left where it is
    /// doesn't pin the list against the mouse wheel.
    pub left_scrolled_to: Option<usize>,
    /// The device card the left panel's cursor or selection is on, when West
    /// would Calibrate Gyro on it (the pad streams a gyro and has a device
    /// node). Set each frame by the left-panel driver, read by the legend.
    pub left_gyro_card: Option<String>,
    /// Gamepad-native settings panel (Hold-Start). Modal: captures dpad/South/
    /// East. `settings_index` is the highlighted row; `settings_editing` is true
    /// while a numeric row is being nudged.
    pub settings_open: bool,
    pub settings_index: usize,
    pub settings_editing: bool,
    /// Focused field index inside a multi-control widget element (gyro rows,
    /// curve option rows, counter min/max, …). Left/right moves between fields
    /// while editing; reset on entering a widget.
    pub field_index: usize,
    /// Highlighted control-point index while inside a response curve
    /// (`CurveDots`/`CurveDot`). Clamped to the curve's point count each frame.
    pub curve_dot: usize,
    /// Envelope curve only: while `true`, the SUSTAIN line is focused instead of
    /// the dots (dpad up/down toggles). In this mode left/right moves the sustain
    /// x rather than walking dots. Reset to `false` on each curve entry.
    pub curve_sustain_focus: bool,
    /// True while the user is holding North to bend the segment (bias mode) at
    /// `CurveDot` level this frame. The config overlay reads it to republish the
    /// `gp_nav_curve_bias` handle-visibility flag with its OWN viewport pass —
    /// `nav_drive_curve_dot` stamps the root viewport's pass, which never matches
    /// the overlay viewport's. Reset each frame the dot editor runs.
    pub curve_bias: bool,
    /// RemapScroll cursor — spans the action buttons (Learn/Special/Add) then
    /// the mapping cards. Up/down moves it; South activates / enters.
    pub card_index: usize,
    /// True mapping-card index of the ENTERED card (`RemapCard`), resolved from
    /// the cursor at entry (cursor minus the action-button count) — or of the
    /// card being moved (`RemapMove`), following it as it moves.
    pub remap_card: usize,
    /// South went down on a focused card in `RemapScroll` and is being watched
    /// for a tap (enter the card) or a hold (pick it up): [`card_south_step`].
    pub card_south_hold: Option<CardSouthHold>,
    /// The active tab and its canvas as they were when a card was picked up,
    /// committed as one undo entry when it's put down.
    pub card_move_baseline: Option<(usize, Box<egui_snarl::Snarl<crate::canvas::NodeData>>)>,
    /// Focused header field inside an entered mapping card (`RemapCard`):
    /// 0=press-mode, 1=time-gap, 2=hold, 3=turbo. Left/right moves between the
    /// fields that apply for the current mode (grayed-out ones are skipped).
    pub card_field: usize,
    /// Which level `RemapCard` returns to on exit. The Remapper enters cards from
    /// `RemapScroll`; Touch Zones enters them from `TzCards`. Set at entry so the
    /// SHARED card-field driver (`nav_drive_remap_card`) pops back to the right
    /// list instead of hard-coding `RemapScroll`.
    pub card_return_level: EditLevel,
    /// Which level `CurveDots` returns to on exit. The Response Curve family exits
    /// to `Widget`; a Touch Zones per-zone curve exits to `TzCards`. Set at every
    /// curve entry so the shared curve driver serves both.
    pub curve_return_level: EditLevel,
    /// Touch Zones line editing (`TzLines`/`TzGrab`). `tz_field` = focused pad
    /// (0 or 1, split mode); `tz_axis` = 0 for a COLUMN divider (vertical line,
    /// moves in X), 1 for a ROW divider (horizontal line, moves in Y); `tz_line`
    /// = index into that axis's interior-edges array. Clamped each frame.
    pub tz_field: usize,
    pub tz_axis: u8,
    pub tz_line: usize,
    /// Which field element the spatial walk has focused (Border reuses
    /// tz_axis/tz_line; Zone/Seam are the new targets). See [`TzFocus`].
    pub tz_focus: TzFocus,
    /// Where the walk last landed on the focused target (global space). An
    /// Area Mapper ring or row border is reachable at several points along it,
    /// so the next step starts from the one you arrived at, not its first.
    pub tz_anchor: Option<egui::Pos2>,
    /// Virtual KB/M picker (opened from a Remapper's Special slot). When open,
    /// the modal grid captures nav input: LS/dpad move the cursor, South appends
    /// the focused pin to the output chord, North resets it, East closes.
    /// `kbm_picker_node`/`_outer` identify the remapper being edited.
    pub kbm_picker_open: bool,
    /// What this picker session is FOR.
    ///
    /// The grid, its spatial navigation and its window are one presentation;
    /// only what an activated cell MEANS differs. Typing is the second purpose —
    /// a JSM comment or a quoted config-file name can't be built out of pin ids,
    /// and neither can the name of a preset — so this is an enum rather than one
    /// more bool beside the chord fields.
    pub kbm_picker_use: PickerUse,
    /// Which side of a JSM line the session is inserting into, and so which
    /// vocabulary its keys stand for.
    pub kbm_slot: JsmSlot,
    /// What has been typed so far, while this session is typing.
    pub kbm_text: String,
    /// The shift latch: what follows comes out shifted.
    pub kbm_text_caps: bool,
    /// A finished session's text, waiting for the node that asked for it.
    ///
    /// Tagged with that node, so a result can't land on whoever looks next. A
    /// second consumer (naming a preset from a pad) wants its own tag rather
    /// than borrowing this one.
    pub kbm_text_done: Option<(egui_snarl::NodeId, String)>,
    /// Index into `kbm_picker::KBM_LAYOUT` of the focused cell. The layout uses
    /// absolute (x,y) positions with separated clusters (nav cluster + arrows +
    /// mouse to the right of the main block), so the cursor is a flat cell index
    /// navigated spatially (nearest-in-direction), not a row/col pair.
    pub kbm_picker_idx: usize,
    pub kbm_picker_node: Option<egui_snarl::NodeId>,
    /// Sub-patch path from the tab canvas to the snarl holding
    /// `kbm_picker_node`: node ids of the subpatch chain, outermost first.
    /// Empty = the node sits directly on the tab canvas. Replaces the old
    /// single-level `outer` (which silently mis-addressed nodes nested more
    /// than one sub-patch deep — drafts written to the wrong snarl).
    pub kbm_picker_path: Vec<usize>,
    /// Draft param the picker appends to — `draft_output` for the Remapper,
    /// `_lean_<side>_draft` for a Lean section. And the phase param to flip into
    /// the learning/learning-equivalent state after a pick (Remapper: `ui_phase`
    /// → "learning"; Lean: `_lean_<side>_phase` → "learning").
    pub kbm_picker_draft_key: String,
    pub kbm_picker_phase_key: Option<String>,
    /// Which side of the mapping the session is filling — the input chord
    /// (`kbm_picker_in_key`) or the output chord (`kbm_picker_draft_key`).
    pub kbm_picker_stage: crate::kbm_picker::PickStage,
    /// The input draft param, for a card with an input to choose (Remapper,
    /// Map Action: `draft_input`). With both keys set, West switches stage.
    pub kbm_picker_in_key: Option<String>,
    /// Offer the inputs only a Remapper can take: the pad's motion and the
    /// touchpad's click zones.
    pub kbm_picker_inputs: bool,
    /// Editing an existing card instead of the draft: `(cards key, index)`.
    /// The in / draft keys then name the card's own `in` / `out` fields, read
    /// and written on that card (see `FlexInputApp::picker_slot_get`).
    pub kbm_picker_card: Option<(String, usize)>,
    /// That card's `in` and `out` as the session last left them. Anything
    /// else changing them — the card deleted, dragged elsewhere, a preset
    /// loaded, an undo — ends the session rather than let it edit whichever
    /// card now sits at that index.
    pub kbm_picker_card_seen: Option<(Option<serde_json::Value>, Option<serde_json::Value>)>,
    /// The active tab and its canvas as they were when a card-edit session
    /// opened, committed as one undo entry when it closes. `None` when an
    /// enclosing edit (an entered card's `edit_baseline`) already covers it.
    pub kbm_picker_undo: Option<(usize, Box<egui_snarl::Snarl<crate::canvas::NodeData>>)>,
    /// The picker tab showing (LB/RB, or a click on its header).
    pub kbm_picker_tab: crate::kbm_picker::PickerTab,
    /// The MIDI tab's focused row: type, channel, number, then Add.
    pub kbm_picker_midi_row: usize,
    /// Focus in the picker's chord list (an index into `TimedChord::elems`)
    /// instead of on the board: Up past the board's top row, or a click.
    pub kbm_picker_list: Option<usize>,
    /// RT held last frame, for its press edge (it inserts a gap).
    pub kbm_picker_prev_rt: bool,
    /// Touch Zones variant: hide the touchpad cluster + offer mouse-movement delta.
    pub kbm_picker_touch_zones: bool,
    /// Keys and the mouse only (`SpecialPickerRequest::kbm_only`): the KB/M tab alone.
    pub kbm_picker_kbm_only: bool,
    /// The open session's `(input, output)` glyph dialects, as the picker last
    /// drew them (its target's body publishes them): the board's touchpad
    /// cluster is a Steam Controller's two pads when the side chosen is one.
    pub kbm_picker_skins: std::cell::Cell<(crate::canvas::remapper_icons::Skin, crate::canvas::remapper_icons::Skin)>,
    /// Pin-id prefix whose cells render disabled for this picker session
    /// (e.g. `menu:{id}` so a Virtual Menu can't target itself). `None` = all
    /// cells usable.
    pub kbm_picker_exclude: Option<String>,
    /// Viewport that requested (and therefore draws) the picker: `None` = the
    /// main window; `Some(id)` = a sub-patch editor viewport. The modal must be
    /// rendered inside the requesting viewport or it pops up on the wrong
    /// window (immediate viewports can't share egui Windows).
    pub kbm_picker_viewport: Option<egui::ViewportId>,
    /// Press-mode picker (opened from a mapping card's press-mode field via
    /// South). Modal: up/down move `press_mode_idx`, South applies the
    /// highlighted mode to card `press_mode_card`, East cancels.
    /// `press_mode_outer` identifies the remapper-family widget being edited.
    pub press_mode_open: bool,
    pub press_mode_idx: usize,
    pub press_mode_card: usize,
    pub press_mode_outer: Option<egui_snarl::NodeId>,
    /// The MIDI editor window (the Remapper's MIDI… button, a card's MIDI
    /// chips). Modal while `Some`: Up/Down walk its rows, Left/Right change the
    /// focused value, South acts, East closes. See `app/nav/midi_modal.rs`.
    pub midi_modal: Option<MidiModal>,
    /// Shortcut-chord learn: which shortcut is currently capturing a gamepad
    /// button combo (None = not learning). While Some, nav input is diverted to
    /// chord capture (accumulate held buttons, latch on full release).
    pub chord_learn: Option<ChordTarget>,
    /// Accumulated chord during capture (canonical button pin ids).
    pub chord_draft: Vec<String>,
    /// Arm-idle latch for chord capture: false right after learn starts; flips
    /// true the first frame all buttons are released. Accumulation only begins
    /// once true, so the South press that STARTED the learn (or any held button)
    /// isn't swept into the chord.
    pub chord_arm_idle: bool,
    /// Config overlay (M3.5): index into this frame's published config-pin
    /// targets of the gamepad-focused tweak-pin. `None` = no focus yet (seeds to
    /// the top-left pin on first directional input). The focused pin's upstream
    /// device passes through to the game, so you feel/steer the parameter you're
    /// adjusting. Clamped to the target count each frame.
    pub config_index: Option<usize>,
    /// Config overlay (M3.6): while a config tweak-pin is being EDITED with the
    /// gamepad, this points the shared nav resolvers (`nav_selected_inner_node`
    /// / `nav_selected_element` / `nav_selected_kind`) at the pin instead of the
    /// sub-patch's own `selected_item`, so the existing widget/curve drivers
    /// (`nav_drive_fields`, `nav_drive_curve_dots`/`_dot`) edit the config pin
    /// with identical UX. `(outer sub-patch node, inner node, element_id)`.
    /// `None` = not editing a config pin (sub-patch nav resolves normally).
    pub config_nav_sel: Option<(egui_snarl::NodeId, egui_snarl::NodeId, String)>,
    /// UI-thread keyboard tapper for the Alt+Tab switcher. Independent of the
    /// device pool (which the I/O thread resets while nav-suppression is on).
    #[cfg(any(windows, target_os = "linux"))]
    pub key_tapper: Option<flexinput_virtual::UiKeyTapper>,
}

impl GamepadNav {
    /// The step the D-pad asks for this frame where it walks a layout, 8-way.
    /// Two directions pressed together are the diagonal between them, and
    /// "together" is within [`DPAD_DIAGONAL_GRACE`]: a straight press waits that
    /// long for the direction beside it, and steps straight once it hasn't come
    /// (or at once when the press is let go of first, a quick tap). A direction
    /// pressed while another has been held past the wait is a step of its own.
    pub fn dpad_step(&mut self, nav: &NavInput) -> Option<NavStep> {
        self.dpad_step_at(nav, std::time::Instant::now())
    }

    pub fn dpad_step_at(&mut self, nav: &NavInput, now: std::time::Instant) -> Option<NavStep> {
        let r = |pin| nav.is_rising(pin) as i8;
        let (rx, ry) = (r("dpad_right") - r("dpad_left"), r("dpad_down") - r("dpad_up"));
        if let Some((s, since)) = self.dpad_pending.take() {
            let waited = now.saturating_duration_since(since);
            if waited < DPAD_PENDING_STALE {
                // The direction beside it arrived: the diagonal.
                let joined = NavStep {
                    x: if s.x == 0 { rx } else { s.x },
                    y: if s.y == 0 { ry } else { s.y },
                };
                if joined.is_diagonal() {
                    return Some(joined);
                }
                if waited < DPAD_DIAGONAL_GRACE && nav.pressed.contains(dpad_pin(s)) {
                    self.dpad_pending = Some((s, since));
                    return None;
                }
                return Some(s);
            }
        }
        if rx == 0 && ry == 0 {
            return None;
        }
        let s = NavStep { x: rx, y: ry };
        if s.is_diagonal() {
            return Some(s);
        }
        self.dpad_pending = Some((s, now));
        None
    }

    /// The step a stick walking a layout takes this frame: its 8-way direction
    /// at once when it's pushed (or turned to a new one), then again at `rate`
    /// steps a second while it's held there. `None` when no step is due.
    ///
    /// Shares the accumulator with the 4-way walks, and keeps `repeat_dir` set
    /// while held: the hand-offs elsewhere in nav clear it to make the next
    /// direction step at once, and this honours that too.
    pub fn stick_repeat(&mut self, stick: egui::Vec2, engage: f32, rate: f32, dt: f32) -> Option<NavStep> {
        let held = self.repeat_step.filter(|_| self.repeat_dir.is_some());
        let Some(step) = stick_step(stick, engage, held) else {
            self.repeat_step = None;
            self.repeat_dir = None;
            self.repeat_accum = 0.0;
            return None;
        };
        if held != Some(step) {
            self.repeat_step = Some(step);
            self.repeat_accum = 1.0;
        }
        self.repeat_dir = stick_dir_past(stick, engage);
        self.repeat_accum += dt * rate;
        if self.repeat_accum >= 1.0 {
            self.repeat_accum -= 1.0;
            Some(step)
        } else {
            None
        }
    }
}

impl Default for GamepadNav {
    fn default() -> Self {
        Self {
            mode: HashMap::new(),
            chord_defer: ChordDefer::default(),
            prev_pressed: HashSet::new(),
            repeat_accum: 0.0,
            repeat_dir: None,
            repeat_step: None,
            dpad_pending: None,
            easy_lane: None,
            picker_lane: None,
            config_lane: None,
            stick_walk_latch: false,
            edit_level: EditLevel::Widget,
            module_part: None,
            module_field: None,
            module_part_item: None,
            last_pad_input: None,
            active_dev: None,
            fine_increment: false,
            jsm_pane: JsmPane::default(),
            jsm_cursor: Default::default(),
            jsm_scrub: 0,
            jsm_list_open: false,
            jsm_baseline: None,
            edit_baseline: None,
            cursor_pos: egui::Pos2::ZERO,
            cursor_visible: false,
            cursor_bounds: None,
            cursor_window_logged: None,
            cursor_last_move: Instant::now(),
            cursor_tex: None,
            start_down_at: None,
            start_hold_fired: false,
            preset_nav_open: false,
            preset_nav_index: 0,
            preset_nav_select: false,
            preset_nav_step: 0,
            alt_tab_active: false,
            rs_arrow_armed: true,
            prev_lt: false,
            prev_rt: false,
            trig_cross: HashMap::new(),
            left_edit: None,
            left_selected: None,
            left_scrolled_to: None,
            left_gyro_card: None,
            config_index: None,
            config_nav_sel: None,
            settings_open: false,
            settings_index: 0,
            settings_editing: false,
            field_index: 0,
            curve_dot: 0,
            curve_sustain_focus: false,
            curve_bias: false,
            card_index: 0,
            remap_card: 0,
            card_south_hold: None,
            card_move_baseline: None,
            card_field: 0,
            card_return_level: EditLevel::RemapScroll,
            curve_return_level: EditLevel::Widget,
            tz_field: 0,
            tz_axis: 0,
            tz_line: 0,
            tz_focus: TzFocus::Zone(0),
            tz_anchor: None,
            kbm_picker_open: false,
            kbm_picker_use: PickerUse::default(),
            kbm_slot: JsmSlot::default(),
            kbm_text: String::new(),
            kbm_text_caps: false,
            kbm_text_done: None,
            kbm_picker_idx: 0,
            kbm_picker_node: None,
            kbm_picker_path: Vec::new(),
            kbm_picker_draft_key: String::from("draft_output"),
            kbm_picker_phase_key: None,
            kbm_picker_stage: crate::kbm_picker::PickStage::Output,
            kbm_picker_in_key: None,
            kbm_picker_inputs: false,
            kbm_picker_card: None,
            kbm_picker_card_seen: None,
            kbm_picker_undo: None,
            kbm_picker_tab: crate::kbm_picker::PickerTab::Kbm,
            kbm_picker_midi_row: 0,
            kbm_picker_list: None,
            kbm_picker_prev_rt: false,
            kbm_picker_touch_zones: false,
            kbm_picker_kbm_only: false,
            kbm_picker_skins: std::cell::Cell::new((
                crate::canvas::remapper_icons::Skin::Xbox, crate::canvas::remapper_icons::Skin::Xbox)),
            kbm_picker_exclude: None,
            kbm_picker_viewport: None,
            press_mode_open: false,
            press_mode_idx: 0,
            press_mode_card: 0,
            press_mode_outer: None,
            midi_modal: None,
            chord_learn: None,
            chord_draft: Vec::new(),
            chord_arm_idle: false,
            #[cfg(any(windows, target_os = "linux"))]
            key_tapper: None,
        }
    }
}

/// Canonical bool pins we track for navigation (face/shoulder/stick-click/
/// menu/dpad buttons). Triggers and sticks are read as analog, separately.
// NOTE: pin ids must match what the backends actually emit
// (`gilrs_backend.rs` BUTTON_MAP_*, `sdl_backend.rs` poll) — `btn_ls`/`btn_rs`
// for stick clicks, `btn_back` for Select/minus, `btn_guide` for Mode/Home.
// `gamepad.rs::standard_outputs()` (the Generic layout) agrees with these now;
// it used to name them btn_lstick/btn_rstick/btn_select/btn_mode, which is why
// nav ignored those buttons on third-party pads.
pub const NAV_BUTTONS: &[&str] = &[
    "btn_south",
    "btn_east",
    "btn_west",
    "btn_north",
    "btn_lb",
    "btn_rb",
    "btn_ls",
    "btn_rs",
    "btn_start",
    "btn_back",
    "dpad_up",
    "dpad_down",
    "dpad_left",
    "dpad_right",
];

/// Which side of a JSM line a picker session is inserting into.
///
/// The two vocabularies are not interchangeable and JSM is right to keep them
/// apart: `S` is the button you press, `X_A` is the button a virtual pad reports
/// when something is bound to it. A setting's value takes neither — a number
/// goes there — so the board has nothing to offer and greys out rather than
/// pretending.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum JsmSlot {
    /// Left of the `=`: a button, by the name JSM reads inputs as.
    #[default]
    Name,
    /// Right of the `=`: a key, a mouse button, a pad output, one of ours.
    Value,
    /// Neither will do here.
    Neither,
}

/// What a KB/M picker session is for. See `GamepadNav::kbm_picker_use`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PickerUse {
    /// Append pins to a Remapper or Touch-Zones output chord.
    #[default]
    Chord,
    /// One key, yielding the name JSM would bind it by — five presses of a
    /// virtual keyboard to spell SPACE is not what a keyboard is for.
    JsmName,
    /// Characters, accumulated until the typist says they are done.
    Text,
}

/// One frame's worth of navigation input for a single device.
#[derive(Clone, Default)]
pub struct NavInput {
    /// Bool pins currently asserted.
    pub pressed: HashSet<String>,
    /// Pins that went from released → pressed this frame.
    pub rising: HashSet<String>,
    pub lstick: egui::Vec2,
    pub rstick: egui::Vec2,
    pub lt: f32,
    pub rt: f32,
    /// Whether each trigger is pressed, as a button: past its calibrated point
    /// ([`read_nav_input_calibrated`]), or half way for a pad read raw.
    pub lt_down: bool,
    pub rt_down: bool,
    /// Local pitch (gyro_y) / yaw (gyro_z), raw deg/s-ish units.
    pub gyro_pitch: f32,
    pub gyro_yaw: f32,
}

impl NavInput {
    pub fn is_rising(&self, pin: &str) -> bool {
        self.rising.contains(pin)
    }
}

fn sig_vec2(signals: &HashMap<(String, String), Signal>, dev: &str, pin: &str) -> egui::Vec2 {
    match signals.get(&(dev.to_string(), pin.to_string())) {
        Some(Signal::Vec2(v)) => egui::vec2(v.x, v.y),
        _ => egui::Vec2::ZERO,
    }
}

fn sig_float(signals: &HashMap<(String, String), Signal>, dev: &str, pin: &str) -> f32 {
    signals
        .get(&(dev.to_string(), pin.to_string()))
        .map(|s| s.as_float())
        .unwrap_or(0.0)
}

fn sig_bool(signals: &HashMap<(String, String), Signal>, dev: &str, pin: &str) -> bool {
    signals
        .get(&(dev.to_string(), pin.to_string()))
        .map(|s| s.as_bool())
        .unwrap_or(false)
}

/// Snapshot the nav-relevant signals for `dev_id` and compute rising edges
/// against `prev_pressed`. Caller stores `out.pressed` back into
/// `prev_pressed` at the end of the frame.
pub fn read_nav_input(
    signals: &HashMap<(String, String), Signal>,
    dev_id: &str,
    prev_pressed: &HashSet<String>,
) -> NavInput {
    let mut pressed = HashSet::new();
    for &pin in NAV_BUTTONS {
        if sig_bool(signals, dev_id, pin) {
            pressed.insert(pin.to_string());
        }
    }
    // D-pad fallback: many pads (Switch Pro, DS4/DualSense) report the d-pad as
    // a HAT axis (`dpad` Vec2 / `dpad_x` / `dpad_y`) rather than the four digital
    // `dpad_*` button pins. Synthesize the digital pins from the axis so nav
    // sees discrete d-pad presses regardless of device. +y = up (gilrs).
    {
        let (dx, dy);
        let v = sig_vec2(signals, dev_id, "dpad");
        if v != egui::Vec2::ZERO {
            dx = v.x;
            dy = v.y;
        } else {
            dx = sig_float(signals, dev_id, "dpad_x");
            dy = sig_float(signals, dev_id, "dpad_y");
        }
        const T: f32 = 0.5;
        if dx > T { pressed.insert("dpad_right".into()); }
        if dx < -T { pressed.insert("dpad_left".into()); }
        if dy > T { pressed.insert("dpad_up".into()); }
        if dy < -T { pressed.insert("dpad_down".into()); }
    }
    let rising: HashSet<String> = pressed.difference(prev_pressed).cloned().collect();

    // Triggers: analog when available, else the digital ZL/ZR buttons (Switch
    // Pro is digital-only and emits `btn_lt_dig`/`btn_rt_dig`, never the analog
    // `left_trigger`/`right_trigger` pins).
    let lt = {
        let a = sig_float(signals, dev_id, "left_trigger");
        if a > 0.0 { a } else if sig_bool(signals, dev_id, "btn_lt_dig") { 1.0 } else { 0.0 }
    };
    let rt = {
        let a = sig_float(signals, dev_id, "right_trigger");
        if a > 0.0 { a } else if sig_bool(signals, dev_id, "btn_rt_dig") { 1.0 } else { 0.0 }
    };

    NavInput {
        pressed,
        rising,
        lstick: sig_vec2(signals, dev_id, "left_stick"),
        rstick: sig_vec2(signals, dev_id, "right_stick"),
        lt,
        rt,
        lt_down: lt > 0.5,
        rt_down: rt > 0.5,
        gyro_pitch: sig_float(signals, dev_id, "gyro_y"),
        gyro_yaw: sig_float(signals, dev_id, "gyro_z"),
    }
}

/// The least share of a trigger's calibrated travel that presses it for navigation and the
/// gamepad shortcuts, whatever its point: a point at rest is for a game to see the lightest
/// touch, and would hold the trigger down for good on a pad resting a hair off zero.
pub const NAV_TRIGGER_LEAST: f32 = 0.3;

/// [`read_nav_input`] with the pad's calibration, as the engine applies it before a patch
/// sees the pad, so it answers navigation as it answers everywhere else: its sticks centred,
/// scaled round and deadzoned, each trigger within its range and pressed from its point (no
/// nearer rest than [`NAV_TRIGGER_LEAST`]) - with its band and its debounce, stepped on
/// `triggers`, `dt` seconds after the last read - and its gyro without its bias. A pad with
/// digital triggers only presses them as they are, and so does one whose analog trigger
/// stays at zero while its button presses.
pub fn read_nav_input_calibrated(
    signals: &HashMap<(String, String), Signal>,
    dev_id: &str,
    prev_pressed: &HashSet<String>,
    cal: &flexinput_engine::eval::PadCalibration,
    triggers: &mut [flexinput_core::automap::TriggerCrossing; 2],
    dt: f32,
) -> NavInput {
    let mut nav = read_nav_input(signals, dev_id, prev_pressed);
    let stick = |right: bool, v: egui::Vec2| {
        let out = cal.stick(right, glam::Vec2::new(v.x, v.y));
        egui::vec2(out.x, out.y)
    };
    nav.lstick = stick(false, nav.lstick);
    nav.rstick = stick(true, nav.rstick);
    for (side, (analog, digital)) in [("left_trigger", "btn_lt_dig"), ("right_trigger", "btn_rt_dig")].into_iter().enumerate() {
        let right = side == 1;
        let (travel, down) = match signals.get(&(dev_id.to_string(), analog.to_string())) {
            Some(raw) => {
                let travel = cal.trigger(right, raw.as_float());
                let (edges, hold) = cal.trigger_edges(right, NAV_TRIGGER_LEAST);
                triggers[side].step(&edges, travel, dt, hold);
                if raw.as_float() <= 0.0 && sig_bool(signals, dev_id, digital) {
                    (1.0, true)
                } else {
                    (travel, triggers[side].down())
                }
            }
            None => {
                let down = sig_bool(signals, dev_id, digital);
                (if down { 1.0 } else { 0.0 }, down)
            }
        };
        if right {
            (nav.rt, nav.rt_down) = (travel, down);
        } else {
            (nav.lt, nav.lt_down) = (travel, down);
        }
    }
    let g = cal.gyro(["gyro_x", "gyro_y", "gyro_z"].map(|pin| sig_float(signals, dev_id, pin)));
    nav.gyro_pitch = g[1];
    nav.gyro_yaw = g[2];
    nav
}

/// Fold another nav-enabled pad's frame into `into`, so several pads drive the
/// UI as ONE controller: buttons union (a hold on one pad survives the other's
/// presses, and a press is one rising edge whichever pad made it), each stick
/// takes the more deflected of the two (a split Joy-Con pair has one stick per
/// half), triggers take the max. Gyro is left alone — the caller picks it from
/// a single pad, since two gyros summed would just add their noise.
pub fn merge_nav_input(into: &mut NavInput, other: &NavInput) {
    into.pressed.extend(other.pressed.iter().cloned());
    into.rising.extend(other.rising.iter().cloned());
    if other.lstick.length() > into.lstick.length() { into.lstick = other.lstick; }
    if other.rstick.length() > into.rstick.length() { into.rstick = other.rstick; }
    into.lt = into.lt.max(other.lt);
    into.rt = into.rt.max(other.rt);
    into.lt_down |= other.lt_down;
    into.rt_down |= other.rt_down;
}

/// Drop the buttons a gamepad shortcut currently owns on `dev_id` (published
/// by `guide_watcher`), so e.g. the D-pad half of a Home+D-pad chord doesn't
/// also step the selection. An owned button stays owned until it's released,
/// so it can't produce a stray rising edge when the mask lifts.
/// Nav buttons a chord of the patch's layer cards uses (Y + touchpad click turning a layer
/// on): such a press acts on release, as a tap, and not at all if the rest of a chord of it
/// came down meanwhile - the press was the card's. Nav acted on Y the moment it went down,
/// before the touchpad click that made it a chord, and the Devices panel opened with every
/// layer switch. Kept between frames.
#[derive(Debug, Default, Clone)]
pub struct ChordDefer {
    /// Each nav button held back, and whether a chord took it.
    held: HashMap<String, bool>,
}

impl ChordDefer {
    /// Hold back this frame's presses of buttons in `chords` and give the released ones
    /// back as taps. `chord_held` says whether all of a chord's buttons are down.
    pub fn apply(&mut self, nav: &mut NavInput, chords: &[Vec<String>], chord_held: impl Fn(&[String]) -> bool) {
        let in_chord = |p: &str| chords.iter().any(|c| c.len() >= 2 && c.iter().any(|x| x == p));
        for p in nav.rising.clone() {
            if in_chord(&p) {
                nav.rising.remove(&p);
                self.held.insert(p, false);
            }
        }
        for (p, taken) in self.held.iter_mut() {
            if chords.iter().any(|c| c.len() >= 2 && c.contains(p) && chord_held(c)) {
                *taken = true;
            }
        }
        let released: Vec<String> = self.held.keys().filter(|p| !nav.pressed.contains(*p)).cloned().collect();
        for p in released {
            if self.held.remove(&p) == Some(false) {
                nav.rising.insert(p);
            }
        }
    }
}

pub fn mask_owned(nav: &mut NavInput, dev_id: &str, owned: &HashSet<(String, String)>) {
    if owned.is_empty() { return; }
    let is_owned = |p: &String| owned.contains(&(dev_id.to_string(), p.clone()));
    nav.pressed.retain(|p| !is_owned(p));
    nav.rising.retain(|p| !is_owned(p));
}

/// True if the device shows any nav activity this frame.
#[allow(dead_code)]
pub fn has_activity(nav: &NavInput) -> bool {
    !nav.pressed.is_empty()
        || nav.lstick.length() > 0.3
        || nav.rstick.length() > 0.1
        || nav.lt_down
        || nav.rt_down
}

fn item_center(item: &LayoutItem) -> egui::Vec2 {
    let (p, s) = item.bbox();
    egui::vec2(p[0] + s[0] * 0.5, p[1] + s[1] * 0.5)
}

fn item_rect(item: &LayoutItem) -> egui::Rect {
    let (p, s) = item.bbox();
    egui::Rect::from_min_size(egui::pos2(p[0], p[1]), egui::vec2(s[0], s[1]))
}

/// Spatial neighbour-finding: from `cur`, the widget a `step` lands on, by the
/// items' body-local rects ([`nearest_rect_toward`]). Returns the top-left-most
/// item when there is no current selection. `None` when no candidate lies that
/// way.
///
/// `editable(i)` gates whether Module item `i` is a gamepad-editable widget
/// (vs a purely visual pin like a scope/vector/oscilloscope display or 3D
/// viewer) — visual pins are pinnable for feedback but must never intercept
/// directional focus. Callers resolve editability against the sub-patch's inner
/// snarl (see `FlexInputApp::sp_item_is_editable`).
pub fn nearest_item_toward(
    items: &[LayoutItem],
    cur: Option<usize>,
    step: NavStep,
    editable: impl Fn(usize) -> bool,
) -> Option<usize> {
    // Only editable Module items are "navigable widgets"; decorations and
    // visual-only pins are passive.
    let navigable = |i: usize| matches!(items.get(i), Some(LayoutItem::Module(_))) && editable(i);

    let cur = match cur.filter(|&i| i < items.len()) {
        Some(i) => i,
        None => {
            // No selection → top-left-most navigable item.
            return items
                .iter()
                .enumerate()
                .filter(|(i, _)| navigable(*i))
                .min_by(|(_, a), (_, b)| {
                    let ca = item_center(a);
                    let cb = item_center(b);
                    (ca.y, ca.x)
                        .partial_cmp(&(cb.y, cb.x))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(i, _)| i);
        }
    };

    nearest_rect_toward(
        item_rect(&items[cur]),
        items.iter().enumerate()
            .filter(|&(i, _)| i != cur && navigable(i))
            .map(|(i, item)| (i, item_rect(item))),
        step,
    )
}

/// Spatial neighbour-finding for the left I/O panel: from `cur` (an index into
/// `targets`), pick the nearest target in screen direction `dir` using each
/// target's rect centre. Mirrors `nearest_in_dir`'s primary-axis + penalised-
/// cross scoring, but over screen rects, and stays inside `cur`'s scroll
/// container while it has anything in that direction. With `cur = None`, seeds
/// at the top-left-most visible target. `None` when nothing lies in the pressed
/// direction.
pub fn nearest_target_rect_in_dir(
    targets: &[LeftNavTarget],
    cur: Option<usize>,
    dir: NavDir,
) -> Option<usize> {
    if targets.is_empty() {
        return None;
    }
    let cur = match cur.filter(|&i| i < targets.len()) {
        Some(i) => i,
        None => {
            // No selection → top-left-most target on screen (not the top of a
            // list that has been scrolled past it).
            return targets
                .iter()
                .enumerate()
                .filter(|(_, t)| t.is_visible())
                .min_by(|(_, a), (_, b)| {
                    let ca = a.rect.center();
                    let cb = b.rect.center();
                    (ca.y, ca.x)
                        .partial_cmp(&(cb.y, cb.x))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(i, _)| i);
        }
    };

    let c = targets[cur].rect.center();
    let home = targets[cur].clip;
    // Best (index, score) in `dir` among the targets `admit` lets through.
    let best_where = |admit: &dyn Fn(&LeftNavTarget) -> bool| {
        let mut best: Option<(usize, f32)> = None;
        for (i, t) in targets.iter().enumerate() {
            if i == cur || !admit(t) {
                continue;
            }
            let o = t.rect.center();
            let dx = o.x - c.x;
            let dy = o.y - c.y;
            let (primary, cross) = match dir {
                NavDir::Right => (dx, dy),
                NavDir::Left => (-dx, dy),
                NavDir::Down => (dy, dx),
                NavDir::Up => (-dy, dx),
            };
            if primary <= 0.0 {
                continue;
            }
            let score = primary + 2.0 * cross.abs();
            if best.map(|(_, s)| score < s).unwrap_or(true) {
                best = Some((i, score));
            }
        }
        best.map(|(i, _)| i)
    };
    // Its own scroll container first, scrolled-out targets included: stepping
    // onto one scrolls it in. Centres alone would leave the input list early —
    // the next card's centre sits deep inside it, often further down than the
    // output card under the list — so the whole list is walked before leaving.
    // Elsewhere only what is on screen: a card scrolled out of the list is
    // still laid out over the output cards, and from there it would pass for
    // the nearest thing above.
    best_where(&|t| t.clip == home)
        .or_else(|| best_where(&|t| t.clip != home && t.is_visible()))
}

/// Map a left-stick vector to a dominant direction once it clears the
/// engage threshold. Returns `None` when near-centred.
pub fn stick_dir(v: egui::Vec2) -> Option<NavDir> {
    stick_dir_past(v, 0.5)
}

/// How far the stick must go before it walks or edits a multi-field editor's
/// fields. Lower than the 0.5 everywhere else: fine-tuning a fader wants the
/// small pushes, and the walk latch (`stick_walk_latch`) is what keeps a scroll
/// from editing on the way.
pub const FIELD_STICK_ENGAGE: f32 = 0.2;

/// `stick_dir` with the engage threshold given.
pub fn stick_dir_past(v: egui::Vec2, engage: f32) -> Option<NavDir> {
    if v.length() < engage {
        return None;
    }
    if v.x.abs() >= v.y.abs() {
        Some(if v.x >= 0.0 { NavDir::Right } else { NavDir::Left })
    } else {
        // Screen Y grows downward; gamepad up-stick is +y in our convention.
        Some(if v.y >= 0.0 { NavDir::Up } else { NavDir::Down })
    }
}

/// A step across a layout, 8-way: the four directions and the diagonals
/// between them. Screen space: `x` right, `y` down, each -1, 0 or 1 (never both
/// 0). What moves a selection over widgets laid out in two dimensions: a pad's
/// face buttons sit in a diamond, and without the diagonals X to Y meant going
/// round by way of something in line with Y.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavStep {
    pub x: i8,
    pub y: i8,
}

impl NavStep {
    pub const UP: NavStep = NavStep { x: 0, y: -1 };
    pub const DOWN: NavStep = NavStep { x: 0, y: 1 };
    pub const LEFT: NavStep = NavStep { x: -1, y: 0 };
    pub const RIGHT: NavStep = NavStep { x: 1, y: 0 };

    /// The direction it goes in, as a unit vector.
    pub fn vec(self) -> egui::Vec2 {
        egui::vec2(self.x as f32, self.y as f32).normalized()
    }

    pub fn is_diagonal(self) -> bool {
        self.x != 0 && self.y != 0
    }

    /// The step as one of the four directions, for what is laid out in a line
    /// (a list, a row of fields). `None` for a diagonal.
    pub fn cardinal(self) -> Option<NavDir> {
        match (self.x, self.y) {
            (0, y) if y < 0 => Some(NavDir::Up),
            (0, _) => Some(NavDir::Down),
            (x, 0) if x < 0 => Some(NavDir::Left),
            (_, 0) => Some(NavDir::Right),
            _ => None,
        }
    }
}

impl From<NavDir> for NavStep {
    fn from(d: NavDir) -> Self {
        match d {
            NavDir::Up => NavStep::UP,
            NavDir::Down => NavStep::DOWN,
            NavDir::Left => NavStep::LEFT,
            NavDir::Right => NavStep::RIGHT,
        }
    }
}

/// Half the arc a stick direction owns, in degrees: a direction wider than a
/// diagonal (25 + 20 = 45 per side of each axis), so a push meant straight up
/// stays up through 25° of slop and a diagonal has to be meant.
const STICK_CARDINAL_HALF_ARC: f32 = 25.0;
const STICK_DIAGONAL_HALF_ARC: f32 = 20.0;
/// How far past its arc the stick may drift before a held direction gives way
/// to the next, so a thumb resting on a boundary doesn't flip between the two
/// (each flip steps at once).
const STICK_HOLD_SLACK: f32 = 8.0;

/// The 8-way step a stick deflection asks for once past `engage`: whichever of
/// the eight directions' arcs it points into. `held` is the step it asked for
/// last frame, kept until the stick has gone [`STICK_HOLD_SLACK`] past its arc.
pub fn stick_step(v: egui::Vec2, engage: f32, held: Option<NavStep>) -> Option<NavStep> {
    if v.length() < engage {
        return None;
    }
    // Screen angle, degrees, 0 = right, 90 = down (stick up is +y; the screen's down).
    let angle = (-v.y).atan2(v.x).to_degrees();
    let off = |s: NavStep| {
        let a = (s.y as f32).atan2(s.x as f32).to_degrees();
        let d = (angle - a).rem_euclid(360.0);
        d.min(360.0 - d)
    };
    let half = |s: NavStep| if s.is_diagonal() { STICK_DIAGONAL_HALF_ARC } else { STICK_CARDINAL_HALF_ARC };
    if let Some(h) = held.filter(|&h| off(h) <= half(h) + STICK_HOLD_SLACK) {
        return Some(h);
    }
    const ALL: [NavStep; 8] = [
        NavStep { x: 1, y: 0 }, NavStep { x: 1, y: 1 }, NavStep { x: 0, y: 1 }, NavStep { x: -1, y: 1 },
        NavStep { x: -1, y: 0 }, NavStep { x: -1, y: -1 }, NavStep { x: 0, y: -1 }, NavStep { x: 1, y: -1 },
    ];
    // The arcs tile the circle, so one always owns the angle.
    ALL.into_iter().find(|&s| off(s) <= half(s))
}

/// How long a straight D-pad press waits for the direction beside it before it
/// steps: a mushy D-pad lands a diagonal's two switches a few tens of
/// milliseconds apart, and stepping on the first sent the walk the wrong way.
pub const DPAD_DIAGONAL_GRACE: std::time::Duration = std::time::Duration::from_millis(60);

/// A held-back straight D-pad press older than this was never asked about
/// again (nav went inside a widget, say): it's dropped, not stepped late.
const DPAD_PENDING_STALE: std::time::Duration = std::time::Duration::from_millis(250);

fn dpad_pin(s: NavStep) -> &'static str {
    match (s.x, s.y) {
        (_, y) if y < 0 => "dpad_up",
        (_, y) if y > 0 => "dpad_down",
        (x, _) if x < 0 => "dpad_left",
        _ => "dpad_right",
    }
}

/// The line a walk over a layout keeps to across its steps, the way a text
/// cursor keeps its column through a short line: the column it went down, the
/// row it went across. Down onto a wide widget from its right, the next step
/// down goes on from the right, not from its middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavLane {
    /// The layout it belongs to (a sub-patch, a picker tab, the config overlay).
    pub scope: u64,
    /// The target it was last on: one selected some other way starts afresh
    /// from its own middle.
    pub at: usize,
    pub x: f32,
    pub y: f32,
}

/// One step of a walk over a layout from `from` (an id and its rect) toward
/// `step`, keeping to `lane` ([`NavLane`]) and moving it on to where it lands.
/// `None`, and the lane as it was, when nothing lies that way.
pub fn step_in_lane(
    lane: &mut Option<NavLane>,
    scope: u64,
    from: (usize, egui::Rect),
    cands: impl IntoIterator<Item = (usize, egui::Rect)>,
    step: NavStep,
) -> Option<usize> {
    let here = lane
        .filter(|l| l.scope == scope && l.at == from.0)
        .map_or(from.1.center(), |l| egui::pos2(l.x, l.y));
    let cands: Vec<(usize, egui::Rect)> = cands.into_iter().collect();
    let next = nearest_rect_in_lane(from.1, here, cands.iter().copied(), step)?;
    let c = cands.iter().find(|(i, _)| *i == next).map_or(here, |(_, r)| r.center());
    *lane = Some(match (step.x, step.y) {
        // Down or up keeps the column; across keeps the row; a diagonal starts
        // a lane of its own.
        (0, _) => NavLane { scope, at: next, x: here.x, y: c.y },
        (_, 0) => NavLane { scope, at: next, x: c.x, y: here.y },
        _ => NavLane { scope, at: next, x: c.x, y: c.y },
    });
    Some(next)
}

/// Where a step from `from` lands among `cands` (an index and a screen rect
/// each), or `None` when nothing lies that way.
///
/// Rect edges, not centres: a wide widget straight below is the next thing
/// down even when its centre is off to one side, and scoring centres is what
/// skipped a Touch Zones pad for the narrower widget under it.
///
/// Up, down, left and right:
/// - A candidate lies that way when it reaches further along the step than
///   `from` does and starts past where `from` starts.
/// - One in line — its rect overlapping `from`'s across the step — always beats
///   one beside it: up from A in a pad's diamond is Y, not X next to it. Beside
///   it, only within 60° of the step; further round is another direction, which
///   the 8-way step can ask for.
/// - Among those, nearest edge to edge along the step, then nearest across it
///   (`13·gap² + offset²`, the weighting Android's focus search uses).
///
/// A diagonal is both of its directions at once: the candidate's centre lies
/// that way on both axes (down-right: right of `from`'s and below it), so
/// what's straight below a wide row isn't its down-right. Nearest edge to edge,
/// then nearest the 45° line.
pub fn nearest_rect_toward(
    from: egui::Rect,
    cands: impl IntoIterator<Item = (usize, egui::Rect)>,
    step: NavStep,
) -> Option<usize> {
    nearest_rect_in_lane(from, from.center(), cands, step)
}

/// [`nearest_rect_toward`] keeping to a lane through `from` at `lane` (see
/// [`NavLane`]): across a straight step, "nearest" is nearest the lane — kept
/// within `from` — not `from`'s middle, and the distance is to a candidate's
/// edge, so whatever the lane runs through is nearest of all.
pub fn nearest_rect_in_lane(
    from: egui::Rect,
    lane: egui::Pos2,
    cands: impl IntoIterator<Item = (usize, egui::Rect)>,
    step: NavStep,
) -> Option<usize> {
    if step.is_diagonal() {
        return nearest_rect_diagonal(from, cands, step);
    }
    let d = step.vec();
    let across = egui::vec2(-d.y, d.x);
    // A rect's extent along a unit axis: (start, centre, end).
    let span = |r: egui::Rect, a: egui::Vec2| {
        let c = r.center().to_vec2().dot(a);
        let h = 0.5 * (r.width() * a.x.abs() + r.height() * a.y.abs());
        (c - h, c, c + h)
    };
    let (f0, fc, f1) = span(from, d);
    let (q0, qc, q1) = span(from, across);
    let at = lane.to_vec2().dot(across).clamp(q0.min(q1), q0.max(q1));
    let mut in_line: Option<(usize, f32)> = None;
    let mut beside: Option<(usize, f32)> = None;
    for (i, r) in cands {
        if !r.is_finite() {
            continue;
        }
        let (a0, ac, a1) = span(r, d);
        // Rounding slack, scaled to the rects: a picker cell is 1 unit, a widget 100s.
        let eps = 1e-3 * ((f1 - f0) + (a1 - a0)).max(1e-3);
        if !(a1 > f1 + eps && a0 > f0 + eps) {
            continue;
        }
        let (b0, bc, b1) = span(r, across);
        // Touching edges are beside, not in line: a grid's cells all touch.
        let tol = 0.02 * ((q1 - q0) + (b1 - b0));
        let lined_up = b1 > q0 + tol && b0 < q1 - tol;
        if !lined_up && (bc - qc).abs() > (ac - fc).max(0.0) * 3f32.sqrt() {
            continue;
        }
        let gap = (a0 - f1).max(0.0);
        // From the lane to the candidate's near edge across (0 when the lane
        // runs through it); its centre only breaks a tie.
        let to_edge = (b0 - at).max(at - b1).max(0.0);
        let score = 13.0 * gap * gap + to_edge * to_edge + 1e-3 * (bc - at).powi(2);
        let slot = if lined_up { &mut in_line } else { &mut beside };
        if slot.map_or(true, |(_, s)| score < s) {
            *slot = Some((i, score));
        }
    }
    in_line.or(beside).map(|(i, _)| i)
}

/// [`nearest_rect_toward`] for a diagonal `step`.
fn nearest_rect_diagonal(
    from: egui::Rect,
    cands: impl IntoIterator<Item = (usize, egui::Rect)>,
    step: NavStep,
) -> Option<usize> {
    let (sx, sy) = (step.x as f32, step.y as f32);
    let c = from.center();
    let mut best: Option<(usize, f32)> = None;
    for (i, r) in cands {
        if !r.is_finite() {
            continue;
        }
        // Centre to centre, positive toward the step on each axis.
        let o = r.center();
        let (dx, dy) = ((o.x - c.x) * sx, (o.y - c.y) * sy);
        if dx <= 0.01 * (from.width() + r.width()) || dy <= 0.01 * (from.height() + r.height()) {
            continue;
        }
        // Edge to edge on each axis, 0 where they overlap.
        let gx = if sx > 0.0 { r.left() - from.right() } else { from.left() - r.right() }.max(0.0);
        let gy = if sy > 0.0 { r.top() - from.bottom() } else { from.top() - r.bottom() }.max(0.0);
        let off = (dx - dy).abs() * std::f32::consts::FRAC_1_SQRT_2;
        let score = 13.0 * (gx * gx + gy * gy) + off * off;
        if best.map_or(true, |(_, s)| score < s) {
            best = Some((i, score));
        }
    }
    best.map(|(i, _)| i)
}

// ── the nav switch, reachable from outside Easy mode ─────────────────────────
//
// The config overlay can be summoned in Advanced mode, and driving it needs a pad
// with nav on — but the only switch for that lived on Easy mode's device card. So
// the Advanced-mode device node header carries it too.
//
// The nav map lives on `FlexInputApp`, which the canvas viewer has no route to
// (it is handed a `Snarl`, not the app), so state goes out through a published
// snapshot and clicks come back through a queue the app drains — the same shape
// as the XInput slot circles, and for the same reason.

/// What the device node header needs to draw the switch.
#[derive(Clone, Default)]
struct NavSnapshot {
    /// Pads with nav currently on.
    on: HashSet<String>,
    /// FlexInput's own virtual output, shown as physical: nav there would feed
    /// our own mappings back into the UI, so the switch is greyed.
    excluded: HashSet<String>,
    /// Every device the switch means anything for. A MIDI port is not one.
    candidates: HashSet<String>,
}

static NAV_SNAPSHOT: std::sync::Mutex<Option<NavSnapshot>> = std::sync::Mutex::new(None);
static NAV_TOGGLES: std::sync::Mutex<Vec<(String, bool)>> = std::sync::Mutex::new(Vec::new());

/// Publish this frame's nav state (called by the app before the canvas draws).
pub fn publish_nav_state(
    on: &HashSet<String>,
    excluded: &HashSet<String>,
    candidates: &HashSet<String>,
) {
    if let Ok(mut g) = NAV_SNAPSHOT.lock() {
        *g = Some(NavSnapshot {
            on: on.clone(),
            excluded: excluded.clone(),
            candidates: candidates.clone(),
        });
    }
}

/// `(nav on, switch greyed)` for a device, or `None` where the switch would mean
/// nothing — a MIDI port, or a device this frame has not heard of.
pub fn nav_state_of(device_id: &str) -> Option<(bool, bool)> {
    let g = NAV_SNAPSHOT.lock().ok()?;
    let s = g.as_ref()?;
    let excluded = s.excluded.contains(device_id);
    if !excluded && !s.candidates.contains(device_id) {
        return None;
    }
    Some((!excluded && s.on.contains(device_id), excluded))
}

/// Queue a nav switch clicked outside the panel that owns the nav map.
pub fn request_nav_toggle(device_id: &str, on: bool) {
    if let Ok(mut q) = NAV_TOGGLES.lock() {
        q.push((device_id.to_string(), on));
    }
}

/// Drain queued nav switches (called by the app each frame).
pub fn drain_nav_toggles() -> Vec<(String, bool)> {
    NAV_TOGGLES
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

#[cfg(test)]
mod nav_switch_tests {
    use super::*;

    fn set(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    // A split Joy-Con pair is one controller: North held on the right half stays
    // held while the left half steps the d-pad, and each press is one edge.
    #[test]
    fn two_nav_pads_merge_into_one_controller() {
        let pad = |id: &str, pins: &[(&str, bool)], stick: (&str, f32)| {
            let mut sig: HashMap<(String, String), Signal> = pins.iter()
                .map(|(p, b)| ((id.to_string(), p.to_string()), Signal::Bool(*b)))
                .collect();
            sig.insert((id.to_string(), stick.0.to_string()),
                Signal::Vec2(glam::Vec2::new(stick.1, 0.0)));
            sig
        };
        let mut signals = pad("L", &[("dpad_down", true)], ("left_stick", 0.6));
        signals.extend(pad("R", &[("btn_north", true)], ("right_stick", 0.2)));
        let prev = set(&["btn_north"]);
        let mut nav = read_nav_input(&signals, "R", &prev);
        merge_nav_input(&mut nav, &read_nav_input(&signals, "L", &prev));
        assert_eq!(nav.pressed, set(&["btn_north", "dpad_down"]));
        assert_eq!(nav.rising, set(&["dpad_down"]));
        assert_eq!(nav.lstick.x, 0.6);
        assert_eq!(nav.rstick.x, 0.2);
    }

    // The switch has to be able to say three different things, and a pad that is
    // simply off must not be confused with one that may not be switched on at all.
    #[test]
    fn the_nav_switch_tells_on_from_off_from_unavailable() {
        publish_nav_state(
            &set(&["gilrs:pad:0"]),
            &set(&["gilrs:ourvirtual:0"]),
            &set(&["gilrs:pad:0", "gilrs:pad:1", "gilrs:ourvirtual:0"]),
        );
        assert_eq!(nav_state_of("gilrs:pad:0"), Some((true, false)), "on");
        assert_eq!(nav_state_of("gilrs:pad:1"), Some((false, false)), "off, can be turned on");
        assert_eq!(
            nav_state_of("gilrs:ourvirtual:0"),
            Some((false, true)),
            "our own output: off and greyed"
        );
        assert_eq!(nav_state_of("midi_in:0"), None, "no switch for a MIDI port");
    }

    // A click has to survive the trip to whoever owns the nav map, and be taken
    // exactly once — draining twice would toggle it back.
    #[test]
    fn a_queued_nav_toggle_is_delivered_once() {
        let _ = drain_nav_toggles();
        request_nav_toggle("gilrs:pad:0", true);
        request_nav_toggle("gilrs:pad:1", false);
        assert_eq!(
            drain_nav_toggles(),
            vec![("gilrs:pad:0".to_string(), true), ("gilrs:pad:1".to_string(), false)]
        );
        assert!(drain_nav_toggles().is_empty(), "drained once, not twice");
    }
}

#[cfg(test)]
mod calibrated_nav_tests {
    use super::*;
    use flexinput_engine::eval::PadCalibration;

    fn signals(pins: &[(&str, Signal)]) -> HashMap<(String, String), Signal> {
        pins.iter().map(|(p, s)| (("pad".to_string(), p.to_string()), *s)).collect()
    }

    fn cal(params: serde_json::Value) -> PadCalibration {
        let map: HashMap<String, serde_json::Value> = serde_json::from_value(params).unwrap();
        PadCalibration::from_params(&map)
    }

    fn read(sigs: &HashMap<(String, String), Signal>, cal: &PadCalibration, trig: &mut [flexinput_core::automap::TriggerCrossing; 2]) -> NavInput {
        read_nav_input_calibrated(sigs, "pad", &HashSet::new(), cal, trig, 1.0 / 60.0)
    }

    /// Navigation takes a pad the way its patch does: the stick inside its deadzone is
    /// still, and past it comes out rescaled from the deadzone's edge.
    #[test]
    fn nav_sticks_keep_the_pads_deadzone() {
        let c = cal(serde_json::json!({ "deadzone": 0.25 }));
        let mut trig = Default::default();
        let inside = read(&signals(&[("left_stick", Signal::Vec2(glam::Vec2::new(0.2, 0.0)))]), &c, &mut trig);
        assert_eq!(inside.lstick, egui::Vec2::ZERO, "inside the deadzone the stick is still");
        let past = read(&signals(&[("right_stick", Signal::Vec2(glam::Vec2::new(0.0, 0.625)))]), &c, &mut trig);
        assert!((past.rstick.y - 0.5).abs() < 1e-4, "rescaled from the deadzone's edge: {:?}", past.rstick);
    }

    /// A trigger presses where its calibrated point is, on the travel within its range - not
    /// at a fixed half of the raw travel.
    #[test]
    fn nav_triggers_press_at_their_calibrated_point() {
        let c = cal(serde_json::json!({ "ltrig_min": 0.1, "ltrig_max": 0.9, "ltrig_digital_threshold": 0.3 }));
        let mut trig = Default::default();
        // 0.3 of 0.1..0.9 is 0.34 raw.
        let short = read(&signals(&[("left_trigger", Signal::Float(0.3))]), &c, &mut trig);
        assert!(!short.lt_down, "short of the point: {}", short.lt);
        let past = read(&signals(&[("left_trigger", Signal::Float(0.4))]), &c, &mut trig);
        assert!(past.lt_down && (past.lt - 0.375).abs() < 1e-4, "past the point, read within the range: {}", past.lt);
        // Uncalibrated, the stock point is nearer rest than a deliberate pull, which presses it.
        let stock = PadCalibration::default();
        let mut trig = Default::default();
        assert!(!read(&signals(&[("right_trigger", Signal::Float(0.2))]), &stock, &mut trig).rt_down);
        assert!(read(&signals(&[("right_trigger", Signal::Float(0.4))]), &stock, &mut trig).rt_down);
        // A pad with only digital triggers presses them as they are, and so does one whose
        // analog trigger stays at zero.
        assert!(read(&signals(&[("btn_lt_dig", Signal::Bool(true))]), &stock, &mut trig).lt_down);
        let mut trig = Default::default();
        let dead_axis = signals(&[("left_trigger", Signal::Float(0.0)), ("btn_lt_dig", Signal::Bool(true))]);
        assert!(read(&dead_axis, &stock, &mut trig).lt_down);
    }

    /// A point at rest - a game seeing the lightest touch - doesn't hold navigation's trigger
    /// down on a pad that rests a hair off zero: it presses at a deliberate pull and lets go
    /// back at rest, press after press.
    #[test]
    fn a_trigger_point_at_rest_still_lets_go_for_navigation() {
        let c = cal(serde_json::json!({
            "ltrig_min": 0.0, "ltrig_max": 0.13, "ltrig_digital_threshold": 0.0, "digital_triggers": true,
            "trig_debounce_ms": 11.0, "trig_hysteresis": 0.01,
        }));
        let mut trig = Default::default();
        let mut downs = Vec::new();
        for v in [0.0004_f32, 0.0004, 0.13, 0.13, 0.13, 0.0004, 0.0004, 0.0004, 0.13, 0.13, 0.0004, 0.0004, 0.0004] {
            downs.push(read(&signals(&[("left_trigger", Signal::Float(v))]), &c, &mut trig).lt_down);
        }
        let presses = downs.windows(2).filter(|w| !w[0] && w[1]).count();
        assert_eq!(presses, 2, "two pulls, two presses: {downs:?}");
        assert!(!downs[downs.len() - 1], "and up again at rest: {downs:?}");
    }

    /// The gyro cursor moves by the gyro less its calibrated bias, so a pad lying still
    /// leaves it still.
    #[test]
    fn the_gyro_cursor_reads_the_gyro_without_its_bias() {
        let c = cal(serde_json::json!({ "gyro_offset": [0.001, 0.004, -0.003] }));
        let mut trig = Default::default();
        let still = read(
            &signals(&[("gyro_x", Signal::Float(0.001)), ("gyro_y", Signal::Float(0.004)), ("gyro_z", Signal::Float(-0.003))]),
            &c,
            &mut trig,
        );
        assert!(still.gyro_pitch.abs() < 1e-6 && still.gyro_yaw.abs() < 1e-6, "{} {}", still.gyro_pitch, still.gyro_yaw);
    }
}

#[cfg(test)]
mod left_nav_tests {
    use super::*;

    /// The Easy panel's shape: an input list scrolling in y 40..500, the
    /// output cards fixed below it.
    fn list() -> egui::Rect { egui::Rect::from_x_y_ranges(0.0..=300.0, 40.0..=500.0) }
    fn outputs() -> egui::Rect { egui::Rect::from_x_y_ranges(0.0..=300.0, 500.0..=800.0) }

    fn target(y0: f32, y1: f32, clip: egui::Rect) -> LeftNavTarget {
        LeftNavTarget {
            rect: egui::Rect::from_x_y_ranges(10.0..=290.0, y0..=y1),
            clip,
            action: LeftNavAction::CycleGamepadOutput,
        }
    }

    /// Cards 0-1 on screen, 2 cut by the list's bottom edge, 3 scrolled out —
    /// laid out over the output cards, as the real layout does.
    fn panel() -> Vec<LeftNavTarget> {
        vec![
            target(50.0, 130.0, list()),
            target(240.0, 320.0, list()),
            target(430.0, 510.0, list()),
            target(620.0, 700.0, list()),
            target(520.0, 640.0, outputs()), // gamepad output
            target(650.0, 770.0, outputs()), // keyboard & mouse
        ]
    }

    /// The report: Down has to carry on down the list, onto the card scrolled
    /// out of it, not jump to the output card whose centre happens to be nearer.
    #[test]
    fn down_walks_the_list_before_leaving_it() {
        assert_eq!(nearest_target_rect_in_dir(&panel(), Some(2), NavDir::Down), Some(3));
    }

    /// Once the last card has been scrolled in, Down leaves for the outputs.
    #[test]
    fn down_from_the_last_card_reaches_the_outputs() {
        let mut p = panel();
        for t in &mut p[..4] {
            t.rect = t.rect.translate(egui::vec2(0.0, -220.0));
        }
        assert_eq!(nearest_target_rect_in_dir(&p, Some(3), NavDir::Down), Some(4));
    }

    /// A card scrolled out of the list lies over the output cards; from there
    /// it must not pass for the nearest thing above.
    #[test]
    fn a_scrolled_out_card_is_not_reachable_from_the_outputs() {
        let p = panel();
        assert_eq!(nearest_target_rect_in_dir(&p, Some(5), NavDir::Up), Some(4));
        assert_eq!(nearest_target_rect_in_dir(&p, Some(4), NavDir::Up), Some(2));
    }

    /// Entering the panel seeds on what is on screen, not on the top of a list
    /// that has been scrolled past it.
    #[test]
    fn entering_seeds_on_the_top_visible_target() {
        let mut p = panel();
        for t in &mut p[..4] {
            t.rect = t.rect.translate(egui::vec2(0.0, -380.0));
        }
        assert_eq!(nearest_target_rect_in_dir(&p, None, NavDir::Left), Some(2));
    }

    /// The cursor and the glow only get the part on screen.
    #[test]
    fn only_the_part_on_screen_is_visible() {
        let p = panel();
        assert_eq!(p[2].visible_rect().max.y, 500.0);
        assert!(!p[3].is_visible());
        assert!(!p[3].visible_rect().contains(egui::pos2(150.0, 660.0)));
    }
}

#[cfg(test)]
mod chord_fire_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn down_fires_once_on_press_edge() {
        let mut st = ChordFireState::default();
        let t = Instant::now();
        // First frame held → fire; subsequent held frames → no fire.
        assert!(chord_fire(&mut st, true, "down", 200.0, t));
        assert!(!chord_fire(&mut st, true, "down", 200.0, t));
        // Release then press again → fires again.
        assert!(!chord_fire(&mut st, false, "down", 200.0, t));
        assert!(chord_fire(&mut st, true, "down", 200.0, t));
    }

    #[test]
    fn long_fires_once_after_hold_elapses() {
        let mut st = ChordFireState::default();
        let t0 = Instant::now();
        // Press: no immediate fire.
        assert!(!chord_fire(&mut st, true, "long", 200.0, t0));
        // Still held, before the gap: no fire.
        assert!(!chord_fire(&mut st, true, "long", 200.0, t0 + Duration::from_millis(100)));
        // Past the gap: fires exactly once.
        assert!(chord_fire(&mut st, true, "long", 200.0, t0 + Duration::from_millis(250)));
        assert!(!chord_fire(&mut st, true, "long", 200.0, t0 + Duration::from_millis(400)));
    }

    #[test]
    fn double_needs_two_taps_within_gap() {
        let mut st = ChordFireState::default();
        let t0 = Instant::now();
        // First tap (press+release): no fire.
        assert!(!chord_fire(&mut st, true, "double", 300.0, t0));
        assert!(!chord_fire(&mut st, false, "double", 300.0, t0 + Duration::from_millis(50)));
        // Second press within the gap: fires.
        assert!(chord_fire(&mut st, true, "double", 300.0, t0 + Duration::from_millis(150)));
    }

    #[test]
    fn double_too_slow_does_not_fire() {
        let mut st = ChordFireState::default();
        let t0 = Instant::now();
        assert!(!chord_fire(&mut st, true, "double", 300.0, t0));
        assert!(!chord_fire(&mut st, false, "double", 300.0, t0 + Duration::from_millis(50)));
        // Second press after the gap: treated as a fresh first tap, no fire.
        assert!(!chord_fire(&mut st, true, "double", 300.0, t0 + Duration::from_millis(500)));
    }
}

/// An open MIDI editor window: which node it edits (addressed like the Special
/// picker's target, so any sub-patch depth works), what for, and the row the
/// pad is on.
#[derive(Clone, Debug)]
pub struct MidiModal {
    pub inner: egui_snarl::NodeId,
    pub path: Vec<usize>,
    pub purpose: crate::canvas::viewer::MidiModalPurpose,
    pub row: usize,
    /// The surface drawing it: `None` = the main window; the picker viewport =
    /// over the game (config overlay); a sub-patch editor's viewport = inside
    /// that editor window, where the click came from.
    pub viewport: Option<egui::ViewportId>,
}

#[cfg(test)]
mod card_south_tests {
    use super::*;
    use std::time::Duration;

    const QUICK: Duration = Duration::from_millis(16);

    /// Run South on card 0 frame by frame: `frames` of (held this frame).
    /// Returns every frame's action.
    fn press(frames: &[bool], can_move: bool) -> Vec<CardSouth> {
        let t0 = Instant::now();
        let mut hold = None;
        let mut prev = false;
        frames.iter().enumerate().map(|(i, &held)| {
            let now = t0 + QUICK * i as u32;
            let (act, keep) = card_south_step(hold, 0, held && !prev, held, prev && !held, can_move, now);
            hold = keep;
            prev = held;
            act
        }).collect()
    }

    /// How many ~16 ms frames make the hold time.
    fn hold_frames() -> usize {
        (CARD_MOVE_HOLD_MS as usize).div_ceil(16) + 1
    }

    #[test]
    fn a_tap_enters_the_card_on_release() {
        let acts = press(&[true, true, false], true);
        assert_eq!(acts, [CardSouth::Wait, CardSouth::Wait, CardSouth::Enter]);
    }

    #[test]
    fn a_hold_picks_the_card_up_once_and_its_release_does_nothing() {
        let mut frames = vec![true; hold_frames()];
        frames.push(false);
        let acts = press(&frames, true);
        assert_eq!(acts.iter().filter(|a| **a == CardSouth::PickUp).count(), 1);
        assert_eq!(*acts.last().unwrap(), CardSouth::Wait, "letting go after the pick-up enters nothing");
        assert!(!acts.contains(&CardSouth::Enter));
    }

    #[test]
    fn where_cards_cant_move_a_hold_is_a_slow_tap() {
        let mut frames = vec![true; hold_frames() * 2];
        frames.push(false);
        let acts = press(&frames, false);
        assert!(!acts.contains(&CardSouth::PickUp));
        assert_eq!(*acts.last().unwrap(), CardSouth::Enter);
    }

    #[test]
    fn a_press_follows_its_card_only() {
        let t0 = Instant::now();
        let (_, hold) = card_south_step(None, 2, true, true, false, true, t0);
        // Focus moved to card 3 while South is down: the press is dropped.
        let (act, hold) = card_south_step(hold, 3, false, true, false, true, t0 + QUICK);
        assert_eq!((act, hold), (CardSouth::Wait, None));
    }

    #[test]
    fn a_press_left_over_from_before_cant_fire() {
        // South went down on card 1, then the widget was left (nothing watched
        // it); back on card 1 with South held again, long after.
        let t0 = Instant::now();
        let (_, stale) = card_south_step(None, 1, true, true, false, true, t0);
        let later = t0 + Duration::from_secs(2);
        let (act, keep) = card_south_step(stale, 1, false, true, false, true, later);
        assert_eq!((act, keep), (CardSouth::Wait, None));
        let (act, _) = card_south_step(stale, 1, false, false, true, true, later);
        assert_eq!(act, CardSouth::Wait);
    }
}

/// Spatial walks over a layout: which rect a step lands on, and which step a
/// stick or a D-pad asks for.
#[cfg(test)]
mod spatial_walk_tests {
    use super::*;

    fn r(x: f32, y: f32, w: f32, h: f32) -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
    }

    /// The reported layout (a user's "Untitled 13"): two curves with their
    /// rows, a Touch Zones pad under both, its cards and a third curve under
    /// that, a Remapper down the right.
    fn untitled_13() -> Vec<(usize, egui::Rect)> {
        vec![
            (4, r(8.0, 260.0, 488.0, 192.0)),   // Touch Zones pad
            (5, r(8.0, 460.0, 236.0, 240.0)),   // its cards
            (6, r(8.0, 28.0, 240.0, 152.0)),    // curve
            (8, r(8.0, 184.0, 240.0, 18.0)),    // its scale row
            (9, r(8.0, 204.0, 240.0, 18.0)),    // its range row
            (10, r(256.0, 28.0, 240.0, 152.0)), // curve
            (11, r(256.0, 184.0, 240.0, 18.0)),
            (12, r(256.0, 204.0, 240.0, 18.0)),
            (15, r(512.0, 28.0, 232.0, 676.0)), // Remapper
            (20, r(256.0, 480.0, 240.0, 180.0)), // curve
            (21, r(256.0, 664.0, 240.0, 18.0)),
            (22, r(256.0, 684.0, 240.0, 18.0)),
        ]
    }

    fn walk(layout: &[(usize, egui::Rect)], from: usize, step: NavStep) -> Option<usize> {
        let here = layout.iter().find(|(i, _)| *i == from).unwrap().1;
        nearest_rect_toward(here, layout.iter().copied().filter(|(i, _)| *i != from), step)
    }

    /// The reported bug: down from either curve's last row skipped the Touch
    /// Zones pad (wide, its centre far off to one side) for the widget under it.
    #[test]
    fn down_from_a_curve_reaches_the_touch_zones_pad_under_it() {
        let l = untitled_13();
        assert_eq!(walk(&l, 9, NavStep::DOWN), Some(4));
        assert_eq!(walk(&l, 12, NavStep::DOWN), Some(4));
        // And on down: the cards on the left, the curve on the right.
        assert_eq!(walk(&l, 4, NavStep::DOWN), Some(5));
        assert_eq!(walk(&l, 4, NavStep { x: 1, y: 1 }), Some(20));
        // Back up from the pad: a row above it, not the curve two rows up.
        assert!(matches!(walk(&l, 4, NavStep::UP), Some(9) | Some(12)));
        // Across: the pad to the Remapper beside it, and back.
        assert_eq!(walk(&l, 4, NavStep::RIGHT), Some(15));
        assert_eq!(walk(&l, 15, NavStep::LEFT), Some(4));
        // Nothing left of the pad (that's where nav hands over to the panel).
        assert_eq!(walk(&l, 4, NavStep::LEFT), None);
        // A diagonal is right AND down: from a curve, the next column's row,
        // not the curve's own row straight below it.
        assert_eq!(walk(&l, 6, NavStep { x: 1, y: 1 }), Some(11));
        assert_eq!(walk(&l, 6, NavStep { x: -1, y: 1 }), None, "nothing left of the left column");
        assert_eq!(walk(&l, 15, NavStep { x: -1, y: 1 }), Some(20));
    }

    /// Off to the side only within 60° of the step: further round is another
    /// direction, which a diagonal asks for.
    #[test]
    fn nothing_far_off_the_step_is_taken_for_it() {
        let l = vec![(0, r(0.0, 0.0, 100.0, 50.0)), (1, r(300.0, 60.0, 100.0, 50.0))];
        assert_eq!(walk(&l, 0, NavStep::DOWN), None, "80° off down");
        assert_eq!(walk(&l, 0, NavStep::RIGHT), Some(1), "beside, but within 60°");
        assert_eq!(walk(&l, 0, NavStep { x: 1, y: 1 }), Some(1));
    }

    #[test]
    fn the_stick_asks_for_the_direction_it_points_in() {
        let at = |deg: f32| {
            let a = deg.to_radians();
            // Stick y is up: 90° here is straight up.
            stick_step(egui::vec2(a.cos(), a.sin()), 0.5, None)
        };
        assert_eq!(at(90.0), Some(NavStep::UP));
        assert_eq!(at(110.0), Some(NavStep::UP), "20° of slop stays up");
        assert_eq!(at(45.0), Some(NavStep { x: 1, y: -1 }), "up-right");
        assert_eq!(at(-45.0), Some(NavStep { x: 1, y: 1 }), "down-right");
        assert_eq!(at(180.0), Some(NavStep::LEFT));
        assert_eq!(stick_step(egui::vec2(0.3, 0.0), 0.5, None), None, "not past engage");
        // Held up, it stays up a little past its arc; let go of, it's the diagonal.
        let past = |held| {
            let a = 61.0_f32.to_radians();
            stick_step(egui::vec2(a.cos(), a.sin()), 0.5, held)
        };
        assert_eq!(past(Some(NavStep::UP)), Some(NavStep::UP));
        assert_eq!(past(None), Some(NavStep { x: 1, y: -1 }));
    }

    fn dpad(rising: &[&str], held: &[&str]) -> NavInput {
        NavInput {
            pressed: rising.iter().chain(held).map(|s| s.to_string()).collect(),
            rising: rising.iter().map(|s| s.to_string()).collect(),
            lstick: egui::Vec2::ZERO,
            rstick: egui::Vec2::ZERO,
            lt: 0.0,
            rt: 0.0,
            lt_down: false,
            rt_down: false,
            gyro_pitch: 0.0,
            gyro_yaw: 0.0,
        }
    }

    /// A mushy D-pad lands a diagonal's two switches tens of milliseconds
    /// apart: a straight press waits for the one beside it.
    #[test]
    fn the_dpad_waits_for_a_diagonal_before_it_steps_straight() {
        let ms = |n: u64| std::time::Duration::from_millis(n);
        let t0 = std::time::Instant::now();
        let ur = NavStep { x: 1, y: -1 };

        // Right lands 40 ms after up: one step, up-right.
        let mut g = GamepadNav::default();
        assert_eq!(g.dpad_step_at(&dpad(&["dpad_up"], &[]), t0), None, "held back");
        assert_eq!(g.dpad_step_at(&dpad(&[], &["dpad_up"]), t0 + ms(20)), None);
        assert_eq!(g.dpad_step_at(&dpad(&["dpad_right"], &["dpad_up"]), t0 + ms(40)), Some(ur));
        assert_eq!(g.dpad_step_at(&dpad(&[], &["dpad_up", "dpad_right"]), t0 + ms(60)), None, "once");

        // Nothing joins it: up, once the wait is over.
        let mut g = GamepadNav::default();
        assert_eq!(g.dpad_step_at(&dpad(&["dpad_up"], &[]), t0), None);
        assert_eq!(g.dpad_step_at(&dpad(&[], &["dpad_up"]), t0 + ms(30)), None);
        assert_eq!(g.dpad_step_at(&dpad(&[], &["dpad_up"]), t0 + ms(65)), Some(NavStep::UP));
        // A direction pressed while up has long been held is a step of its own.
        assert_eq!(g.dpad_step_at(&dpad(&["dpad_right"], &["dpad_up"]), t0 + ms(300)), None);
        assert_eq!(g.dpad_step_at(&dpad(&[], &["dpad_up", "dpad_right"]), t0 + ms(370)), Some(NavStep::RIGHT));

        // A quick tap steps as it's let go of, without waiting out the rest.
        let mut g = GamepadNav::default();
        assert_eq!(g.dpad_step_at(&dpad(&["dpad_down"], &[]), t0), None);
        assert_eq!(g.dpad_step_at(&dpad(&[], &[]), t0 + ms(25)), Some(NavStep::DOWN));

        // Two at once go diagonally at once.
        let mut g = GamepadNav::default();
        assert_eq!(g.dpad_step_at(&dpad(&["dpad_down", "dpad_left"], &[]), t0), Some(NavStep { x: -1, y: 1 }));

        // One held back and never asked about again isn't stepped late.
        let mut g = GamepadNav::default();
        assert_eq!(g.dpad_step_at(&dpad(&["dpad_up"], &[]), t0), None);
        assert_eq!(g.dpad_step_at(&dpad(&[], &[]), t0 + ms(400)), None);
    }

    /// The reported bug: down onto the wide Touch Zones pad from the right-hand
    /// curve, the next step down went to the cards on the left. It keeps to the
    /// lane it came down: the curve under the right of the pad, and back up.
    #[test]
    fn a_walk_keeps_to_the_lane_it_came_down() {
        let l = untitled_13();
        let rect = |i: usize| l.iter().find(|(j, _)| *j == i).unwrap().1;
        let mut lane = None;
        let mut at = 12; // the right-hand curve's range row
        let go = |lane: &mut Option<NavLane>, at: &mut usize, step: NavStep| {
            let next = step_in_lane(lane, 1, (*at, rect(*at)),
                l.iter().copied().filter(|(i, _)| i != at), step);
            *at = next.expect("a step");
            *at
        };
        assert_eq!(go(&mut lane, &mut at, NavStep::DOWN), 4, "onto the pad");
        assert_eq!(go(&mut lane, &mut at, NavStep::DOWN), 20, "on down the right, not to the cards");
        assert_eq!(go(&mut lane, &mut at, NavStep::UP), 4);
        assert_eq!(go(&mut lane, &mut at, NavStep::UP), 12, "back up the right");
        // From the left-hand curve it's the left all the way.
        let (mut lane, mut at) = (None, 9);
        assert_eq!(go(&mut lane, &mut at, NavStep::DOWN), 4);
        assert_eq!(go(&mut lane, &mut at, NavStep::DOWN), 5);
        // A lane for one widget is no lane for another: selected some other way,
        // the pad walks from its middle again.
        let mut stale = Some(NavLane { scope: 1, at: 12, x: 400.0, y: 213.0 });
        let mut pad = 4;
        assert_eq!(go(&mut stale, &mut pad, NavStep::DOWN), 5, "from the pad's middle: the cards");
    }
}

#[cfg(test)]
mod combo_rising_tests {
    use super::*;

    fn nav(pressed: &[&str], rising: &[&str]) -> NavInput {
        NavInput {
            pressed: pressed.iter().map(|s| s.to_string()).collect(),
            rising: rising.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    /// A combo goes down when all of it is held and one of it was just pressed - not while
    /// it stays held, not with part of it, not unassigned.
    #[test]
    fn a_combo_rises_once_all_of_it_is_held() {
        let lb = vec!["btn_lb".to_string()];
        assert!(combo_rising(&nav(&["btn_lb"], &["btn_lb"]), Some(&lb)));
        assert!(!combo_rising(&nav(&["btn_lb"], &[]), Some(&lb)), "held, not pressed");
        let pair = vec!["btn_back".to_string(), "btn_rb".to_string()];
        assert!(!combo_rising(&nav(&["btn_rb"], &["btn_rb"]), Some(&pair)), "half of it");
        assert!(combo_rising(&nav(&["btn_back", "btn_rb"], &["btn_rb"]), Some(&pair)));
        assert!(!combo_rising(&nav(&["btn_lb"], &["btn_lb"]), None));
        assert!(!combo_rising(&nav(&["btn_lb"], &["btn_lb"]), Some(&[])));
    }

    /// Each shortcut target reads and writes its own setting: none shares another's.
    #[test]
    fn every_shortcut_target_has_its_own_setting() {
        use ChordTarget as T;
        let all = [T::SeeThrough, T::Panic, T::Overlay, T::Pin, T::ConfigOverlay, T::PhaseOverlay,
            T::MappingsOverlay, T::PrevTab, T::NextTab, T::LayoutTabPrev, T::LayoutTabNext];
        let mut s = crate::settings::AppSettings::default();
        for (i, &t) in all.iter().enumerate() {
            *s.chord_mut(t) = Some(vec![format!("b{i}")]);
            if let Some(m) = s.chord_mode_mut(t) {
                *m = format!("m{i}");
            }
            if let Some(g) = s.chord_gap_ms_mut(t) {
                *g = i as f32;
            }
        }
        for (i, &t) in all.iter().enumerate() {
            assert_eq!(s.chord(t), &Some(vec![format!("b{i}")]), "{t:?}");
            assert_eq!(s.chord_mode_mut(t).map(|m| m.clone()), (!t.in_app()).then(|| format!("m{i}")), "{t:?}");
            assert_eq!(s.chord_gap_ms_mut(t).map(|g| *g), (!t.in_app()).then_some(i as f32), "{t:?}");
        }
        // The defaults: the layout's tabs on LB / RB, the patch tabs on Home with them.
        let d = crate::settings::AppSettings::default();
        assert_eq!(d.chord(T::LayoutTabNext), &Some(vec!["btn_rb".to_string()]));
        assert_eq!(d.chord(T::PrevTab), &Some(vec!["btn_guide".to_string(), "btn_lb".to_string()]));
    }
}

#[cfg(test)]
mod chord_defer_tests {
    use super::*;

    fn frame(d: &mut ChordDefer, pressed: &[&str], prev: &mut HashSet<String>, chord_down: bool) -> HashSet<String> {
        let pressed: HashSet<String> = pressed.iter().map(|s| s.to_string()).collect();
        let mut nav = NavInput {
            rising: pressed.difference(prev).cloned().collect(),
            pressed: pressed.clone(),
            ..Default::default()
        };
        *prev = pressed;
        let chords = vec![vec!["btn_north".to_string(), "btn_touchpad".to_string()]];
        d.apply(&mut nav, &chords, |_| chord_down);
        nav.rising
    }

    /// Y alone still drives nav, on release; Y + touchpad click (a layer card's chord)
    /// never does.
    #[test]
    fn a_layer_chords_press_is_the_cards() {
        let mut d = ChordDefer::default();
        let mut prev = HashSet::new();
        assert!(frame(&mut d, &["btn_north"], &mut prev, false).is_empty(), "held back while it may be a chord");
        assert!(frame(&mut d, &[], &mut prev, false).contains("btn_north"), "a tap on release");
        assert!(frame(&mut d, &["btn_north"], &mut prev, false).is_empty());
        assert!(frame(&mut d, &["btn_north"], &mut prev, true).is_empty(), "the chord came down");
        assert!(frame(&mut d, &[], &mut prev, false).is_empty(), "the card's, not nav's");
        // Other buttons are untouched.
        assert!(frame(&mut d, &["btn_south"], &mut prev, false).contains("btn_south"));
    }
}
