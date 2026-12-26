# FlexInput UI Architecture

## Overview

The UI crate (`crates/ui`) implements the entire user interface using egui (embedded GUI) with wgpu rendering. It manages multiple canvas instances, overlay windows, device panels, and handles the complex interaction between user input and the processing engine.

**Key Characteristics:**
- Multi-tab patch management
- Sub-patch editor windows with nested canvases
- Three transparent overlay viewports (info, menu, config)
- Easy mode vs Advanced mode layouts
- Gamepad UI navigation system
- Real-time device status visualization

---

## Main Application Structure (`app.rs`)

### FlexInputApp State (~4600 lines)

> The struct listings in this document are **representative, not exhaustive or
> field-exact** — `FlexInputApp`, `Canvas`, and `AppSettings` each carry far more fields
> than shown, and field names drift. Treat the source files as authoritative; the
> listings here are for orientation. (Sections that give exact serialized shapes — e.g.
> `NodeData`, `ProcessingOutput`, the persistence types — ARE kept field-accurate.)

The main application struct holds the live UI state (a subset):

```rust
pub struct FlexInputApp {
    // Core engine communication
    engine: Engine,
    proc_graph: ArcGraph,              // UI→Processing graph publishing
    proc_device_signals: ArcSignals,   // I/O→UI device signal reading
    proc_outputs: Arc<Mutex<ProcessingOutput>>,  // Processing→UI output reading
    
    // Tab management
    tabs: Vec<PatchTab>,
    active_tab: usize,
    
    // Device pools
    shared_virtual_devices: SharedDevicePool,
    devices: Vec<PhysicalDevice>,      // UI snapshot of physical devices
    
    // Settings & persistence
    settings: AppSettings,
    
    // Overlay windows
    overlay_visible: bool,
    config_overlay_visible: bool,
    
    // Gamepad navigation
    gamepad_nav: GamepadNav,
    
    // Hotkey systems
    panic_shortcut: PanicShortcut,
    pin_toggle_requested: Arc<AtomicBool>,
    overlay_toggle_requested: Arc<AtomicBool>,
    
    // GPU recovery state
    gpu_stalled: bool,
}
```

### PatchTab Structure

Each tab represents an independent patch with its own canvas and settings:

```rust
pub struct PatchTab {
    pub title: String,
    pub file_path: Option<PathBuf>,
    pub bound_exes: Vec<String>,           // Auto-switch processes
    pub canvas: Canvas,                     // Main graph editor
    pub virtual_panel: VirtualDevicePanel,  // Top device panel
    pub bypassed: bool,                     // Manual bypass flag
    pub auto_bypass: bool,                  // Auto-bypass when process not focused
    pub easy_state: EasyState,              // Transient Easy mode state
    pub view_salt: u64,                     // Pan/zoom persistence key
    pub overlay: OverlayLayout,             // Info overlay pinned elements
    pub config: OverlayLayout,              // Config overlay pinned elements
}
```

### SubPatchEditor Structure

Nested sub-patch editor windows:

```rust
struct SubPatchEditor {
    tab_idx: usize,                    // Parent tab index
    node_id: NodeId,                   // Parent subpatch node ID
    parent_editor_idx: Option<usize>,  // Grandparent editor (for nested)
    canvas: Canvas,                     // Inner graph editor
    open: bool,
    last_clipboard_gen: u64,           // Detect cross-boundary paste
    last_synced_parent_gen: Option<u64>,  // Skip redundant syncs
    last_inner_gen: Option<u64>,       // Skip write-back if unchanged
}
```

---

## Canvas System (`canvas/mod.rs`)

### Canvas Structure

The `Canvas` struct wraps egui-snarl for visual graph editing:

```rust
pub struct Canvas {
    pub snarl: Snarl<NodeData>,        // Core graph data structure
    
    // Undo/redo management
    undo_stack: Vec<Snarl<NodeData>>,  // Max 50 levels
    redo_stack: Vec<Snarl<NodeData>>,
    committed_fingerprint: u64,        // FNV-1a hash for change detection
    pending_value_baseline: Option<Snarl<NodeData>>,  // Commit-on-settle capture
    
    // Clipboard operations
    clipboard: Option<ClipboardData>,
    clipboard_gen: u64,                // Detect genuine user copies
    
    // Mutation tracking
    mutation_gen: u64,                 // Incremented on any snarl change
    
    // Sub-patch editor state
    pending_edit_subpatch: Option<NodeId>,
    pending_expose_module: Option<(NodeId, String, [f32; 2])>,
    is_inner: bool,                    // True if this is a sub-patch inner canvas
    pinned_inner_ids: HashSet<usize>,  // Nodes pinned to outer body
    
    // View management
    last_view_center_canvas: Option<egui::Pos2>,
    pending_view_action: Option<PendingViewAction>,
    spawn_glow: HashMap<NodeId, Instant>,  // One-shot glow effects
    view_salt: u64,                    // Independent pan/zoom key
}
```

### NodeData Structure

The snarl node payload — the UI's node type (independent of the legacy `core::NodeInstance`):

```rust
pub struct NodeData {
    pub module_id: String,
    pub display_name: String,
    pub category: String,
    pub inputs: Vec<PinDescriptor>,
    pub outputs: Vec<PinDescriptor>,
    pub params: HashMap<String, serde_json::Value>,  // ALL module config
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpatch: Option<Box<UiSubPatch>>,  // present only when module_id == "subpatch"
    #[serde(skip)]
    pub extra: NodeExtra,                    // live-only, NEVER persisted
}
```

`NodeExtra` is transient per-frame state fed from the processing thread's outputs — it
is `#[serde(skip)]`, so none of it lands in a `.fxp`. Representative fields (see
`canvas/node.rs` for the full set):

```rust
pub struct NodeExtra {
    pub last_signals: Vec<Option<Signal>>,          // latest input signals (readout/body)
    pub last_out: Vec<Option<Signal>>,              // latest captured outputs (e.g. two-way curve)
    pub history: VecDeque<Vec<Option<f32>>>,        // scope / vectorscope rolling samples
    pub layout_unlocked: bool,                      // body is in layout-edit mode
    pub trig_capture: Option<Vec<Vec<Option<f32>>>>,// frozen trigger-scope waveform
    // … aux_f32 (counter reset), trig_* accumulation, repaint-gate hashes, …
}
```

> There is no `NodeStatus` enum or `automap_glow` field on `NodeData` — the live/
> disconnected dot and AutoMap glow are derived at render time, not stored here.

### UiSubPatch Structure

Nested sub-patch definition for the UI:

```rust
pub struct UiSubPatch {
    pub display_name: String,
    pub pins_in: Vec<SubPatchPin>,
    pub pins_out: Vec<SubPatchPin>,
    pub snarl: Box<Snarl<NodeData>>,  // Inner graph
    pub items: Vec<LayoutItem>,        // pinned widgets + decorations (paint order)
    pub overlay_items: Vec<LayoutItem>,// info-overlay pins that travel with the preset
    pub config_items: Vec<LayoutItem>, // config-overlay tweak-pins that travel with it
}

// One Z-ordered list mixes exposed module widgets and decorations:
pub enum LayoutItem {
    Module(ExposedModule),  // { inner_node_id: usize, element_id: String, pos, size, … }
    Deco(LayoutDecoration), // text / svg / image / shape
}
```

> There is no `PinnedItem` type. A pinned widget is a `LayoutItem::Module(ExposedModule)`,
> where `element_id` selects WHICH part of the module body to expose (`"default"` = the
> whole body). The same `LayoutItem`/`ExposedModule` shape is reused for the info and
> config overlays (`OverlayLayout.items`).

### Canvas Operations

**Undo/Redo:**
- `push_undo()` - Clone current snarl, clear redo stack
- `undo()` / `redo()` - Swap between stacks
- `track_value_edits()` - Commit-on-settle for param edits (sliders, text fields)
- Fingerprint-based change detection using FNV-1a hash

**Clipboard:**
- `copy_selected()` - Copy nodes + internal wires (excludes device.source/sink)
- `paste()` - Insert with offset, validate wire indices
- Cross-boundary paste via app-level clipboard shared across canvases

**Sub-patch Editing:**
- `pending_edit_subpatch` - Request to open editor window
- Sync from outer→inner on open, inner→outer on close
- Mutation gen tracking avoids redundant clones

---

## Overlay Windows

### Info Overlay (`overlay.rs`)

Transparent always-on-top viewport showing:
- Device status indicators
- Signal readouts for selected nodes
- Scope visualizations (oscilloscope, vectorscope)
- Pinned module widgets from `OverlayLayout`

**Window Properties:**
- `WS_EX_TRANSPARENT` + `WS_EX_LAYERED` for see-through effect, PLUS
  `WS_EX_NOREDIRECTIONBITMAP` — without the latter the DWM composites an opaque white
  sheet under the window (applied via the vendored egui-winit patch; see
  DEVELOPMENT_GUIDELINES.md pitfall #10)
- Click-through input handling
- Independent repaint rate (10-60 Hz configurable)

**In a window** (`overlay_in_window`, Settings → Pin & overlays): the same layout in an
ordinary window of its own — titled "FlexInput Info Overlay" for a capture (OBS) to find, in
the taskbar, never click-through — showing the screen's layout scaled to fit (`fit_screen`).
Its background takes one of two forms (`overlay_window_transparent`):

- *A colour to key out* (default) — the panel is filled with `overlay_window_bg` and OBS's
  Color Key filter removes it.
- *Transparent* — the viewport builder is `with_transparent(true)` and the panel is left
  unpainted, so eframe's transparent clear of an immediate viewport (`[0,0,0,0]`) leaves the
  widgets' own alpha; OBS's Window Capture with the **Windows 10** method takes it directly,
  no filter (the Win32 method drops the alpha and fills those parts black).

Transparency is a creation-time window style (winit applies it as the window is made; egui's
later `ViewportCommand::Transparent` sets a winit flag nothing reads), so changing the setting
closes the window for one frame and opens it afresh where it stood — see
`window_transparent_id` in `overlay.rs`. A transparent window needs
`WS_EX_NOREDIRECTIONBITMAP` from the same creation (the vendored patch now keys on
transparency alone), otherwise its never-painted GDI redirection surface composites as an
opaque white sheet that only a resize or DPI change flushes.

### Virtual Menu Overlay (`menu_overlay.rs`)

Second transparent viewport for gamepad navigation:
- Summoned by open menus in the graph
- Fully independent of info overlay visibility
- Handles menu state machine and card rendering

### Config Overlay M3 (`config_overlay.rs`)

Third transparent viewport for live parameter tweaking:
- Summoned by keyboard chord or Guide button
- Interactive over its panel, click-through elsewhere
- Renders the SAME pinned elements the sub-patch body does (`render_pinned_element`)
  and drives them through the SAME nav editors (see the reuse rule in
  DEVELOPMENT_GUIDELINES.md pitfall #9); any element with a non-empty
  `nav_element_fields` list is editable here for free.

**Live-topology passthrough (`app/config_route.rs`).** The overlay's defining trick:
while you tweak a param over a running game, the inputs used to NAVIGATE the overlay
are suppressed, but the input the tweaked param actually affects PASSES THROUGH so you
feel the change live. For source-like params (a Knob/Constant with no physical
upstream) this can't be derived by tracing upstream, so the resolver traces DOWNSTREAM
from the tweak node to the virtual sink pin(s) it modulates — honoring **live
selection** at gate nodes (Selector/Switch/Dropdown/fork, read from
`node.extra.last_signals`) — then collects the physical inputs feeding those sinks.
A physical stick that doesn't currently resolve to any virtual stick is "free" to be
the tweak control; if both sticks are routed, the D-pad drives the editor
(`ControlInput` / `control_input_from_pins` in `config_route.rs`). The passthrough
channel is a `HashSet<(device, pin)>`, not a single device.

**An unresolved set passes nothing of a pad.** The fallback used to be "an empty pin
list = the whole device", and that is where a pad's right stick driving the game's
mouse came from: a pin fed off the AutoMap bus, a source-like Knob, anything the
resolver cannot name pins for, let the whole pad through — the overlay cursor's stick,
the d-pad's, the gyro's, all of it. `config_blocks_pin` (in `app.rs`, tested) is that
rule in one function: for a pad, only the pins the resolver NAMED pass; a setting that
cannot say what it feeds is not felt on the pad at all. Only a running Real World
Calibration sweep keeps the whole-pad reading, since the pad's stick and turn are what
it measures, in the game; non-pad physical devices (keyboard, mouse) keep the old
reading.

**A stick has one job: the pointer, the editor, or the game's output.** The second
layer, `config_nav_reserved_pins` (`app/nav/config.rs`; the pure rule is
`nav_reserved_pins(sweep, editing, control, felt)`), keeps the pins the overlay drives
with out of the game. `PinFelt` (`app/config_route.rs`, `PinFelt::from_pins`) says which
continuous inputs the focused pin passes through to be felt — `rs`, `ls`, `gyro` — and
the guiding fact is that the reticle is FlexInput's own, not the OS cursor: on a patch
that routes the right stick to a mouse, aiming at a pin swung the game's aim. So an
input the game is feeling is never the input the overlay steers with:

| state | who edits | the pointer | passed through (felt) |
| --- | --- | --- | --- |
| the walk (nothing open) | — | right stick + gyro | nothing |
| `LeftStick` + `felt.rs` (a curve on the right stick, RWS stick aim) | D-pad | **left stick + gyro** | **right stick** |
| `LeftStick`, nothing felt (a knob) | left stick | right stick + gyro | the trigger pins |
| `LeftStick` + `felt.gyro` (RWS rotation, a curve on the gyro) | left stick | right stick, **no tilt** | the gyro pins |
| `RightStick` (the pin is felt on the left stick) | right stick | right stick in a curve's dots; hidden while a dot is dragged | left stick |
| `Dpad` (both sticks routed to the game) | D-pad | none, the pointer rests, tilt included | both sticks |

The pointer carries the gyro term exactly as the layout's does, and gives it up only on
a pin felt on the gyro — `config_update_cursor(…, gyro_fine)` for the pointer, and
`nav_reserved_pins` keeps the gyro from the game in the same breath. A resting pointer
claims no tilt either.

The mirror pair is the UX the user drives by: a curve on the RIGHT stick is walked with
the d-pad and pointed with the LEFT stick — LT/RT add and delete the dot the pointer is
on, the d-pad steps between dots — while the stick's own curve is felt in the game; a
curve on the LEFT stick inverts it. RWS Aim answers its own passthrough: the IMU pins
**and** the stick the module aims with, as a whole group (`rws_passthrough_pins`), the
stick from `trace_rws_flick_source` (the Flick pin's physical source) falling back to the
module's own `flick_stick` dropdown — **not** `_rws_flick_stick`, which the graph build
stamps onto the ENGINE node only, so reading it from the UI snarl answers empty. That
answer is **unioned** with whatever the upstream trace found (`merge_pins`), because for
an RWS pin the trace answers the rotation input alone: an arm that only ran when the
trace failed is what left the aiming stick muted — and left it to the pointer — through
two rounds of fixes. The legend advertises the stick actually in play
(`app/nav/legend.rs`).

**A blocked stick blocks its whole group.** `stick_group_siblings` (same file as the
block) expands every blocked stick name to the Vec2 and its two axes: the engine
zeroes exactly the names it is handed, an SDL pad reports the axes (and
`device.source` pairs them into the Vec2), so half a stick is both a mouse mapping
running on the axis nobody blocked and an axis that sticks. Debug builds print one
`[ui block] passthrough <dev + pins> reserved <n> sweep <bool>` line whenever the
answer changes — that line says exactly why a pin reaches the game.

**A node's source-block and the UI's are not the same request.** On the engine side,
`NodeState::source_block` is zeroed into `dev_sigs` at the start of the next tick, and
its pins' live values are snapshotted into `unblocked_src` so the module that asked for
the mute keeps reading them: that is how a Virtual Menu navigates on a stick it has
taken from the game, and how RWS Aim runs its flick stick and stick aim while the stick
is muted for the rest of the patch. The UI's block went into the same set, and the
snapshot was the deepest leak: with the overlay open and the right stick blocked, RWS
read the stick from `unblocked_src` and steered the game's mouse off the very stick the
overlay's cursor was aimed with — turning stick aim off in the patch was the only thing
that stopped it, and the gyro path never leaked because the RWS pin passes the IMU pins
by design. `NodeState::ui_block` now marks the UI's part of the block (the processing
thread injects it with the block every tick, `eval_graph_tick` clears it with
`source_block`), and the snapshot skips exactly those pins: a UI block is a block all
the way down, while a menu keeps what it blocks for itself. Test:
`a_ui_block_is_not_revived_for_the_module_that_reads_pre_block_values`
(`crates/engine/src/eval/tests.rs`).

**Overlay pins travel with the sub-patch preset.** Config/Info overlay pins are stored
per-tab (`PatchTab.overlay`/`config`), but a pin exposed from inside a sub-patch is
attributed into that sub-patch's `UiSubPatch.overlay_items`/`config_items` on save and
materialized back onto the tab on load (`attribute_overlays_into_subpatches` /
`materialize_subpatch_overlays` in `canvas/node.rs`). So a factory `.fxsp` preset can
ship built-in overlays. First-level sub-patches only.

---

## Device Panels

### VirtualDevicePanel (`panels/virtual_devices.rs`)

Top panel showing virtual output devices:
- List of active virtual pads (XInput, DS4, DualSense, KeyMouse)
- Per-device status indicators (connected, bypassed)
- Quick actions (ping rumble, calibrate, settings)
- Device creation/destruction via shared pool

### PhysicalDevicePanel (`panels/physical_devices.rs`)

Bottom panel showing connected physical devices:
- Device list with family icons (Xbox, PS4, PS5, Switch Pro)
- Live signal visualization (stick deflection, button state)
- Calibration access for analog sticks/triggers
- HIDHide masking controls

### Floating Heading Tabs

Both panels use floating heading tabs that can be collapsed:
- Animated collapse/expand with `ctx.animate_bool_with_time()`
- Anchored to canvas edges with 1px offset
- Visual grouping via darker background fill

---

## Easy Mode vs Advanced Mode

### Easy Mode Layout

Simplified preset-driven workflow:

```
┌─────────────────────────────────────────┐
│  [Tab Bar]                              │
├──────────┬──────────────────────────────┤
│ Devices  │  Preset Dropdown             │
│ (slide)  ├──────────────────────────────┤
│          │  Sub-patch Body              │
│          │  (center panel)              │
│          ├──────────────────────────────┤
│          │  Pinned Widgets Row          │
└──────────┴──────────────────────────────┘
```

**Characteristics:**
- Left panel slides in/out with collapse animation
- No direct graph editing
- Any patch: Easy mode shows the top-level sub-patches ticked for it (`easy/subpatches.rs`),
  each a section of the tab row above the body holding its own layout tabs; LB / RB walk
  them all. The Devices panel wires only into and out of the **primary** sub-patch, and only
  its own device nodes (`easy/wiring.rs` `Managed`); wiring made in Advanced mode is kept.
  An AutoMap Selector a sub-patch feeds is the output hub (`wiring::output_hub`): output
  devices are wired from it instead, so they follow the sub-patch it passes on at run time
- Preset-based workflow (`.fxsp` files), a preset link per sub-patch
- Layers (`crate::layers`): chips pinned in the tab bar after File/Auto (the pinned cluster
  grows with them) for the active patch's own layers, and at the end of each sub-patch's
  header for its own. Each has a colour (`layer_color`, `PALETTE`) and an optional icon.
  What the layers on, the hovered chip's and the armed one change is published per frame
  (`Canvas::layer_tints` → `layers::publish_tints`): `layers::mark_node` frames and badges a
  changed module from `final_node_rect`, `tint_element` (called by
  `register_exposable_element`) and `tint_pin` (by `render_pinned_element`) tint the controls
  whose `element_fields` name a changed param. Paths are from the top canvas: a canvas sets
  its prefix as it draws (`set_tint_prefix`), a pin draws from inside its sub-patch
  (`with_pin_tint`; a whole-module pin marks controls inside it). A changed control shows the
  layer's value: the viewer's `before_node`/`after_node` (egui-snarl patch) and
  `render_pinned_element` put the layer's scalar values in for the drawing
  (`show_layer_values`) and take them out (`hide_layer_values`), queuing an edit made there for
  the layer (`take_layer_edits` → `Canvas::edit_layer_value`). Tinted rects are noted per pass;
  `layers::accent` and egui's selected buttons (`egui::style::set_selection_accent_hook`, an
  egui patch, also the slider fill) wear the layer's colour inside them. Graphs draw the
  layer's curve over theirs (`paint_curve_overlays`: response, two-way, ASTH EQ, reshape,
  envelope). A control is matched to its params by its gamepad table, else by its own name
  (`control_keys`, with a few aliases); one registered under no name gets only the module
  frame. A layer's card list keeps the patch's layer-switching cards
  (`flexinput_core::layers::merge_cards`, in the engine and when armed). Click turns a
  layer on/off (`flexinput_engine::request_layer`); right-click › Edit settings arms it
  (`Canvas::arm_layer`): its settings go into the canvas, what changes is recorded into the
  layer on Done editing (`disarm_layer`), and the patch's own come back. While armed the
  canvas keeps its undo history aside and saves use `Canvas::base_snarl`. Cards turn
  layers on from the Choose picker's Layers tab (`layer:{id}` pins, Hold / Toggle / On / Off;
  names from `macro_icons::layer_registry`). The **Layer Activator** module (`module.layer_activator`)
  is the wired-input way in: it lists the layers of the canvas it sits on — `Canvas::show`
  publishes that canvas's prefix (`set_layer_canvas_prefix`), and the body reads its level's
  layers with `layers::scope_layers` — with one Float input per layer, the row naming it in its
  colour and picking Hold / Toggle / On / Off. Rows and pins are kept in step with the layer list
  by `Canvas::sync_layer_activators` (run from the app update loop, next to `give_layers_own_ids` /
  `give_cards_ids`, so it bumps `mutation_gen` on the frame a layer changed — a body that only
  reacted to that change would have no user input in an open sub-patch editor and its pins would
  churn without persisting). The engine publishes the matching `layer:{id}` pins into the macro
  namespace (`eval_layer_activator_node`), reusing the same stack and analog blending.
  The activator's `layer_rows` param is **structural**: no layer may change the path that switches
  it on (the feedback-loop guard; the cards that target layer pins are already always the patch's).
  The graph carries the layers
  (`ProcessingGraph.layers`, `layers::engine_table`), and the engine switches them while the
  patch runs (`flexinput_engine::layers`): the layer turned on last wins a setting two change.
  A card in **Analog** press mode carries its input's live push onto the layer's Hold pin and
  the engine blends the layer's numbers in by how far it is pushed, so a trigger half-pulled
  gives half the change and letting go slides it back; the Toggle / On / Off pins stay digital.
  The engine publishes each layer's live level (`active_layer_levels`), and a shown value
  blends by it (`Tint.level`, `Tint::blend`): a module on screen previews a trigger
  half-pulled at half its change, frame by frame; an edit made on the blended value records
  the layer's value at full (`hide_layer_values`).
  Right-click › **Modulation mode** makes the layer shift the patch's values instead of
  replacing them: its chip wears a `Δ`, every numeric setting becomes the shift from the
  patch's own value (`layers::toggle_modulation`) and the absolutes are kept in
  `Layer::abs_settings` so turning the mode off puts them back. Editing a modulation layer
  shows the value the shift lands on (`put_settings`/`changed_settings` pass `modulation`), as
  does a modulation layer showing over a module (`show_layer_values`); an edit there is
  recorded back as a shift (`edit_layer_value`). A module's own menu that offers layers (a JSM
  tab strip) reads the absolute value a modulation layer lands on (`layer_infos`).
  Every consumer blends from the same base the engine does (`layers::shift_base`: the
  node's value, the `base` recorded on the setting for a param the node omits, the
  module's default) — reading the recorded base over a node's own value that has moved
  since makes the preview land where the engine does not, and re-measuring a shift off
  the live value drifts it.
  **Modulation layers draw dashed** — chip, module frame (`mark_node`), tinted control
  (`paint_tint`) — and their dashes march while the layer is on or being edited
  (`dash_round_rect`, a time-based phase). A tinted control under a modulation layer wears a
  delta chip (`+0.5`, scaled to the live level) and shows its line on hover
  ("Aim: gain 2.5 → 3 (+0.5)", `tint_line`), as does the module's badge.
  The chip and the **mod fill** ride the control's value, not its label: `field_rect`
  finds the field's own rect from the rects bodies publish for the pad's focus glow
  (`gp_nav_field_rects`, keyed by inner node and element), and where a body publishes
  none (the full module body on the canvas) a labelled pill's split is measured from
  the gamepad table's label, so the frame, the fill and the chip all sit on the number
  cell. The fill maps the value range across that rect — logarithmically over a
  decade-wide one (`band_frac`; Real World Scale's 0.01..50 puts its 1.0 mid-band) —
  and marks where the patch's value stands, filled to where the layer lands it. Its
  range comes from the gamepad table (`field_range`) or, where the table has none, the
  widget's params (`Tint.lo/hi`: a knob's 0..1 / -1..1, a dropdown's option indices).
- A **knob** under a modulation layer keeps its own dot: `show_layer_values` leaves
  the param alone and publishes a `ModHint` (the base and where the shift lands) that
  the body reads, and `draw_knob_mod_band` draws the shift from the dot along the
  arc (a dial) or the track (an h/v fader) in the layer's colour.
- The preview blends like the engine (`Tint::blend` mirrors `blend_value`): floats
  lerp, ints step through the whole values as the layer comes on (no half option).
  A curve is not written into the module: the module draws its own shape and keeps
  its own dots to drag, and the layer's change is drawn *over* it - the shape it
  morphs toward by its level (`curve_tint_keys` → `blend_curves`), which the live
  dot, trail and arrow ride (response, two-way, envelope, reshape and the shared
  curve editor). `blend_curves` blends points and bends together on the knots of
  both curves: a piece of a bent segment is another bent segment (bend scaled by
  the square of the part, as `curve_insert_point` does), so the morph is exact at
  both ends - the patch's shape at 0, the layer's dots and bends at 1 - and
  samples as the two curves' samples lerped between, whatever their dot and bend
  counts. A layer's curve edits (dragging a dot while armed, or the layer being
  shown whole) stay the layer's absolute shape.
- Pinned widgets for parameter access
- Gamepad navigation optimized

### Advanced Mode Layout

Full node-based graph editor:

```
┌─────────────────────────────────────────┐
│  [Tab Bar]                              │
├─────────────────────────────────────────┤
│  Virtual Devices Panel (collapsible)    │
├─────────────────────────────────────────┤
│                                         │
│           CANVAS (snarl editor)         │
│                                         │
│                                         │
├─────────────────────────────────────────┤
│  Physical Devices Panel (collapsible)   │
└─────────────────────────────────────────┘
```

**Characteristics:**
- Side panels for device management
- Full graph editing capabilities
- Sub-patch editor windows
- All module types available
- Keyboard shortcuts enabled

---

## Gamepad UI Navigation (`gamepad_nav.rs` + `app/nav/*.rs`)

### Where the switch lives

Turning nav on for a pad is a per-device flag (`GamepadNav::mode`, seeded from
`settings.gamepad_ui_nav_default`). The switch is drawn by
`easy::io_panel::nav_toggle_button` in **two** places: Easy mode's device card,
and the **`device.source` node header** in Advanced mode. Both are needed because
the config overlay can be summoned in either mode, and driving it takes a pad with
nav on — in Advanced there is no device card to reach the flag from.

The canvas viewer is handed a `Snarl`, not the app, so it has no route to the nav
map. State goes out through a published snapshot and clicks come back through a
queue the app drains (`publish_nav_state` / `nav_state_of` / `request_nav_toggle` /
`drain_nav_toggles`) — the same shape as the XInput slot circles, and for the same
reason. The publish happens ahead of the central panel so a click and the state it
shows are never a frame apart. `nav_state_of` returns `None` where the switch would
mean nothing (a MIDI port), and `(false, greyed)` for FlexInput's own virtual
output shown as physical, where nav would feed our own mappings back into the UI.

The header's label spells the state out (`on` / `off` / `unavailable`) rather than
relying on the icon's fill: a greyed icon button in a node header is easy to click
at and conclude nothing happened, when the answer is that the pad is barred from
nav — which is what `own_virtual_device_ids` decides, and its ViGEm tier claims by
plug order, so a real pad of the same family as a deployed virtual one can be
caught by it.

### GamepadNav state + the EditLevel machine

All nav state lives in one runtime-only (never serialized) struct, `GamepadNav`, on
`FlexInputApp`. The core is an **`EditLevel` state machine** — the current level
decides what dpad/sticks/buttons do:

```rust
pub enum EditLevel {
    Widget,       // moving selection between sub-patch widgets
    Editing,      // editing a scalar/dropdown/multi-field widget
    CurveDots,    // inside a response curve: highlight a dot, RT/LT add/remove
    CurveDot,     // moving the highlighted dot in X/Y; hold-North edits curvature
    RemapScroll,  // inside a remapper-family widget: move/reset/delete/Learn cards
    RemapCard,    // inside one entered card: left/right fields, up/down edits
    RemapMove,    // a card picked up (hold South): up/down move it, South edits, East drops
    TzLines,      // inside a Touch Zones / Virtual Menu FIELD (see TzFocus below)
    TzGrab,       // a focused divider is grabbed and being nudged
    TzCards,      // inside the TZ/menu mapping CARDS widget (zone tab + Learn flow)
}
```

Key runtime fields: `mode: HashMap<String,bool>` (per-device nav-enabled),
`field_index` (focused field in the multi-field editor), `tz_focus`, `cursor_pos`/
`cursor_visible` (RS/gyro pointer), `config_nav_sel` (the config-overlay's selected
`(outer, inner, element)`).

> The older `NavDevice { id, enabled, mode }` / `NavMode { Idle, Cursor, … }` shape
> described in earlier drafts of this doc does not exist — `EditLevel` + `GamepadNav`
> is the real model.

### Touch Zones / Virtual Menu field nav — spatial walk

Inside a TZ/menu field (`EditLevel::TzLines`), focus is a `TzFocus`:

```rust
pub enum TzFocus { Border, Zone(usize), Seam /* radial origin */ }
```

The walk is **spatial and geometry-based** (no grid/tree special-casing): each frame
the renderer publishes `gp_nav_tz_targets` = (pass, `Vec<(kind, a, b, center)>`) in
global screen space (kind 0=zone, 1=border, 2=seam), stamped with `nav_pass`. A dpad/LS
press moves to the nearest target of the OPPOSITE type in that screen direction, so
focus alternates zone↔border in any layout (radial angular wrap is free in screen
space). Actions by focus: a **Border** grabs/recenters/removes a divider; a **Zone**
sets `sel_zone` (retargeting the cards widget) and RT/LT divide it along each axis; the
**Seam** rotates the radial origin. The shared radial mouse editor is
`menu_body::radial_border_editor` (used by both the pinned body and the config overlay,
so radial fields are mouse-editable everywhere).

### The unified multi-field editor

Most editable rows are NOT bespoke — they route through one generic editor,
`nav_drive_fields`, driven by a per-element field table `nav_element_fields`
(`app/nav/fields.rs`). Left/right walk fields; up/down (or South/RT) edit the focused
one (`Value` nudge, `Enum`/`EnumPair` cycle, `Toggle` flip); West=fine, North=reset.
See DEVELOPMENT_GUIDELINES.md → *"Gamepad field-editor lockstep triad"* for the
invariant every editable row must satisfy (`nav_element_fields` ↔
`publish_nav_field_rects` ↔ `elem_has_fields`, including conditional sub-fields).

### Viewport-agnostic highlight pass (`nav_pass`)

Selection highlights are published by the nav driver in the ROOT viewport but must
also render in the config-overlay viewport. Because `ctx.data` is shared across
viewports while `cumulative_pass_nr()` is per-viewport, selection channels gate on
`crate::widgets::nav_pass(ctx)` (the driver's stored pass), while renderer-published
rect channels stay on `cumulative_pass_nr()`. This is the single most-regressed bug
class in the UI — see DEVELOPMENT_GUIDELINES.md → pitfall #6 for the classification
rule before adding any new highlight.

### Navigation Controls

**Gamepad Mapping:**
- Left stick / D-pad: walk the widgets (8-way, keeping to a lane), and step
  through what is inside the widget once entered
- Right stick / gyro: the pointer — it roams while the pad walks the widgets, is
  kept inside the widget once entered, and pages an overflowing card list from its
  edge (see *Nav Cursor* below)
- South (A/Cross) / RT: confirm, enter
- East (B/Circle) / LT: back, cancel
- North: show/hide the left Devices panel at the walk; reset the value being
  edited, deeper
- West: fine increments (and lower stick sensitivity) while editing
- LB / RB: the layout's tabs at the walk; a widget's own use for them inside
- LS click / RS click: undo / redo
- Start: tap = the preset list, hold = the gamepad Settings panel
- Select (Back): the OS window switcher
- Guide button: Summon config overlay (M3)

**Chord Detection:**
- Multi-button combinations for special actions
- Configurable in Settings → Gamepad Navigation
- Global shortcuts independent of nav device

### Nav Widget Types

```rust
pub enum NavWidgetKind {
    None,              // Not interactable (label, graph)
    Value,             // Knob / constant - enter to edit
    Dropdown,          // Select from list
    Toggle,            // Switch on/off
    Curve,             // Response curve editor
    Remapper,          // AutoMap remapper body
    MultiField,        // Row of editable fields
    TouchZones,        // Zone configuration
    TouchZoneCards,    // Mapping card editor
}
```

### Nav Cursor: the RS / gyro pointer, and the window it is kept in

The right-stick + gyro pointer (`GamepadNav::cursor_pos`, driven by
`app::update_nav_cursor` — and by `nav_drive_config_overlay`'s
`config_update_cursor` while the overlay owns nav, where the gyro is deliberately
left out) is the pad's way of POINTING at a widget: on a curve it is where RT
adds and LT deletes a dot, on the Easy body it picks the stop South enters, in a
Touch Zones / Area Mapper field it picks a zone, a border, a seam. Its reticle is
drawn by `draw_nav_cursor` (the overlay draws the same texture in its viewport,
so the main window skips its own).

While the pad is INSIDE a widget the pointer is kept inside it —
`app::nav::nav_cursor`, `nav_cursor_lock` → `nav_cursor_window`:

| Edit level | The cursor's window | Where it comes from |
| --- | --- | --- |
| `Widget` (the walk) | the whole screen / monitor, as it always did | nothing narrows it: pointing at a widget is how a widget gets entered |
| `CurveDots`, `CurveDot` | the curve's **graph** rect | `nav_curve_geom_id` (published by every curve body) |
| `RemapScroll`, `RemapCard`, `RemapMove`, `TzCards` | the card list's **visible band**, cut by the widget's rect | `gp_nav_remap_viewport`, published by `remapper_mapping_card_pixel` with the list's scale |
| `Editing`, `TzLines`, `TzGrab` | the widget's rect | Easy body's `gp_nav_item_rects` (keyed by `selected_item`); the overlay's focused pin rect |
| nothing published, or a rect a body stopped drawing | the whole screen / monitor (the old behaviour) | `nav_rect_is_fresh` |

The walk is deliberately left roaming: the window was bounded to the selected
widget for one release, and the pointer spent its time bumping its walls with
nothing to point at when the aim was the widget next door — a pointer that cannot
pick a widget leaves the walk to the d-pad alone, which is what the d-pad is for.

A card list that overflows scrolls under the pointer: parked within
`EDGE_SCROLL_BAND` px of the band's top/bottom edge it publishes a per-frame
delta on the SAME `gp_nav_remap_scroll` channel the body's own reveal uses
(`nav_scroll_into_view`), ramped to `EDGE_SCROLL_SPEED` screen px/s at the edge —
and in the LIST's px, which is why the band channel carries the list's scale:
a pin's visual scale is its layer transform's `scaling`, not `ui.scale_factor()`.
A d-pad card step asks for its reveal later in the frame, so focus-following
outranks the pointer, and the consumer clamps the offset, so asking past either
end is harmless.

The rects are read with the pass of the viewport whose copy of the widget the pad
is on — `cumulative_pass_nr_for(nav_cursor_view(overlay))` — since the overlay and
the main window number their passes separately, and a stale rect (a list that
stopped drawing) never locks the cursor: `nav_rect_is_fresh`.

`GamepadNav::cursor_bounds` says the cursor is locked INSIDE a widget; the Easy
body then stops following it with the layout's own page auto-scroll, because the
pointer is paging the widget there and the two scrolls fought at the shared edge.
At the walk it is `None`, and the layout follows the cursor, as it always did.
Debug builds print one `[nav cursor]` line per change of window: which level,
what rect, and whether it pages a list.

The selection glow around a widget is a separate thing (see
`draw_remap_card_glow` / `gp_nav_glow` above): the cursor is a pointer, not a ring.

---

## Settings Window (`settings.rs`)

### AppSettings Structure

Persisted configuration (~200 fields):

```rust
pub struct AppSettings {
    // Thread rates
    pub sample_rate_hz: u32,         // Processing thread rate (500-2000)
    pub polling_hz: u32,             // I/O thread device poll rate (500-4000)
    
    // Visual
    pub theme: Theme,                // Dark / Light / System
    pub contrast: Contrast,          // UI contrast level
    pub see_through_active: bool,    // Transparent canvas background
    pub see_through_alpha: f32,      // Alpha for see-through (0.0-1.0)
    
    // Device defaults
    pub default_stick_deadzone: f32,
    pub default_gyro_mult: f32,
    pub default_mouse_sensitivity: f32,
    pub default_rumble_floor: f32,
    pub default_rumble_max: f32,
    pub default_rumble_exp: f32,
    
    // Hotkeys
    pub panic_shortcut: PanicShortcut,
    pub pin_shortcut: PinShortcut,
    pub overlay_shortcut: PinShortcut,
    pub config_overlay_shortcut: PinShortcut,
    
    // Behavior
    pub ui_mode: UiMode,             // Easy / Advanced
    pub auto_switch: bool,           // Switch tab on foreground process
    pub persist_virtual_devices: bool,  // Keep devices across restarts
    pub keep_workspace: bool,        // Restore all tabs on launch
    
    // Gamepad nav
    pub gamepad_ui_nav_default: bool,
    pub gamepad_chords_nav_only: bool,
    
    // Repaint rates
    pub bg_repaint_hz: u32,          // Background repaint rate (1-30 Hz)
}
```

### Settings Persistence

**Storage Location:** `%APPDATA%\FlexInput\settings.json`

**Save Triggers:**
- On every change (debounced to avoid excessive I/O)
- On application exit (`on_exit()`)
- During GPU recovery relaunch

**Migration:**
- Versioned settings schema
- Automatic migration on load for older formats
- Backward compatibility maintained across releases

---

## Thread Communication

### UI → Processing (Graph Publishing)

```rust
// In FlexInputApp::update()
let (graph_snap, dirty_uids) = build_processing_graph(&snarl, defaults);
self.proc_graph.store(Arc::new(graph_snap));  // ArcSwap publish
```

**`build_processing_graph()` converts Snarl→ProcessingGraph:**
1. Walk all nodes in snarl
2. Resolve wire connections to `input_sources` indices
3. Extract device source/sink metadata
4. Recursively build inline subgraphs
5. Return `(ProcessingGraph, Vec<usize>)` — the graph plus the list of dirty node UIDs

### Processing → UI (Output Reading)

```rust
// In FlexInputApp::update()
match self.proc_outputs.try_lock() {  // Non-blocking read
    Ok(mut out) => {
        for (&(uid, pin), &sig) in &out.node_outputs {
            self.eval_cache.insert((NodeId(uid), pin), sig);
        }
        // Apply display state (last_inputs, last_outputs, scope_samples)
        apply_display_state(&mut snarl, None, &last_inputs, &last_outputs, &scope_lookup);
    }
    Err(_) => {}  // Skip if processing thread is writing
}
```

**`ProcessingOutput` structure** (`crates/engine/src/thread.rs`):
```rust
pub struct ProcessingOutput {
    pub node_outputs: HashMap<(usize, usize), Option<Signal>>,  // (node_uid, pin) → signal
    pub last_inputs: HashMap<usize, Vec<Option<Signal>>>,
    pub last_outputs: HashMap<usize, Vec<Option<Signal>>>,      // captured outputs (two-way curve)
    pub scope_pending: Vec<(usize, Vec<Option<f32>>)>,
}
```

Sink routing to the I/O thread goes through a SEPARATE lock (`SinkBus`), not
`ProcessingOutput`, so the I/O thread never contends on the UI/processing mutex.

### I/O → UI (Device Signals)

```rust
// In FlexInputApp::update()
let snap = self.proc_device_signals.load_full();  // ArcSwap load
self.last_signals = (*snap).clone();
```

**`ArcSignals` wraps:**
```rust
pub struct ArcSignals {
    signals: ArcSwap<HashMap<(String, String), Signal>>,
}
```

Used for live signal display in canvas viewer (oscilloscopes, readouts).

---

## Canvas Viewer (`canvas/viewer.rs`)

### FlexViewer Structure

Stateless renderer for snarl nodes:

```rust
pub struct FlexViewer<'a> {
    pub descriptors: &'a [ModuleDescriptor],
    pub ctx: egui::Context,
    pub live_device_ids: &'a HashSet<String>,
    pub live_signals: &'a HashMap<(String, String), Signal>,
    pub device_rates: &'a HashMap<String, u32>,
    pub panic_shortcut: &'a PanicShortcut,
    pub physical_devices: &'a [PhysicalDevice],
    
    // Request state (consumed after rendering)
    pub pending_wire_menu: Option<WireMenuRequest>,
    pub rename_request: Option<RenameRequest>,
    pub edit_subpatch_request: Option<NodeId>,
}
```

### Node Rendering Pipeline

1. **Header** - Module name, category badge, status dot
2. **Body** - Module-specific widget (curve editor, knob, etc.)
3. **Inputs/Outputs** - Pin circles with signal type colors
4. **Wires** - Colored by SignalType (Float=blue, Bool=yellow, Vec2=green)

### Specialized Viewers

Per-module-type renderers in `canvas/viewer/` subdirectory:
- `automap_*.rs` - AutoMap node viewers
- `curve_*.rs` - Response curve editors
- `remapper_*.rs` - Remapper card editors
- `touch_zones.rs` - Zone configuration UI
- `waveform.rs` - Oscilloscope and Trigger Scope: bodies, pinned displays and control rows
  (one painter; a `Spec` per module — param keys, trigger column, time direction, Freeze)
- `scopes.rs` - Readout and vectorscope rendering

---

## Icon System (`macro_icons.rs`, `canvas/remapper_icons.rs`, `menu_body.rs`)

Every icon site — Macro ports, the shared `icon_picker_button` (Menu header + per-zone
overrides, Touch Zones per-zone overrides, Macro-output body, SVG layout decorations) —
funnels through ONE resolver: `macro_icons::macro_port_icon_texture(ctx, icon_key,
icon_svg, size)`. An `icon_key` is one of:
- a **build-time SVG file stem** (`ALL_ICONS`, grouped by sub-folder into
  `ICON_CATEGORIES`), or
- an empty key with `icon_svg` carrying a user-loaded custom SVG, or
- the dynamic **`gp:<pin>`** gamepad-glyph scheme (see below).

### Dynamic gamepad glyphs (`gp:<pin>`)

A `gp:<pin>` key (e.g. `gp:btn_south`, `gp:touchpad_touch`) renders in the currently
connected pad's family style and restyles live when the pad changes. The picker's
synthetic **"Gamepad inputs"** category lists `remapper_icons::GAMEPAD_INPUT_PINS`
(faces, dpad, bumpers/triggers, sticks+clicks, menu/system, touchpad click/touch/swipe,
paddles). Resolution: `macro_port_icon_texture`'s `gp:` branch →
`icon_key_svg_bytes(key, current_gp_skin(ctx))` → `remapper_icons::gp_pin_svg(skin,
pin)`, with the texture cached by (skin, pin, size). See DEVELOPMENT_GUIDELINES.md →
*"Dynamic gamepad-glyph icons"* for the native-fallback rule and the VID/PID-vs-id-string
skin-derivation gotcha.

---

## Window Management

### Main Window Properties

Configured in `app/src/main.rs` as an `eframe::NativeOptions` with a `ViewportBuilder`:

```rust
let native_options = eframe::NativeOptions {
    viewport: egui::ViewportBuilder::default()
        .with_title("FlexInput")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([800.0, 500.0])
        .with_decorations(false)   // custom title bar
        .with_resizable(true)
        .with_transparent(true)    // see-through canvas support
        .with_icon(icon),
    depth_buffer: 32,              // 3D Controller viewer depth testing
    wgpu_options,
    ..Default::default()
};
```

### Overlay Viewport Creation

Each overlay is a deferred/immediate egui viewport keyed by a stable id
(`overlay.rs`, `menu_overlay.rs`, `config_overlay.rs`):

```rust
let viewport_id = egui::ViewportId::from_hash_of("fxi_overlay");
let builder = egui::ViewportBuilder::default()
    .with_title_shown(false)
    .with_always_on_top()
    .with_transparent(true)
    .with_taskbar(false)
    // + WS_EX_NOREDIRECTIONBITMAP / click-through via the vendored egui-winit patch
    ;
ctx.show_viewport_immediate(viewport_id, builder, |vctx, _class| {
    // render overlay contents into `vctx`
});
```

(There is no `egui::Viewports::try_new` API — the real entry point is
`ctx.show_viewport_immediate` / `show_viewport_deferred`.)

### GPU Loss Recovery

**Detection:** Vendored egui-wgpu raises `GPU_LOST` atomic flag

**Recovery Flow:**
1. Save crash-recovery snapshot (`recovery.json`)
2. Set HIDMaestro helper to persist=ON (keep devices alive)
3. Relaunch self via `std::process::Command::new(&exe)`
4. New instance detects `FLEXINPUT_GPU_RECOVERY` env var
5. Reclaim persisted virtual devices from helper
6. Restore patch from recovery snapshot

**Stall Mode:** If GPU lost while game is foreground:
- Don't relaunch immediately (would fight game for device)
- Stall GUI thread, keep input/engine threads running
- Relaunch when FlexInput returns to foreground

---

## Performance Optimizations

### Repaint Throttling

```rust
// In app.rs update()
let bg_throttle = vp_minimized || !vp_focused;
REPAINT_SUPPRESSED.store(bg_throttle, Ordering::Relaxed);

// Consumers use request_repaint_throttled() instead of ctx.request_repaint()
pub fn request_repaint_throttled(ctx: &egui::Context) {
    if !REPAINT_SUPPRESSED.load(Ordering::Relaxed) {
        ctx.request_repaint();
    }
}

### Snarl Clone Optimization

```rust
// Only clone snarl when pointer/keyboard interaction is active
let needs_snapshot = ui.ctx().input(|i| {
    i.pointer.any_down()
        || i.pointer.any_released()
        || i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))
});
let pre_snapshot = if needs_snapshot { Some(self.snarl.clone()) } else { None };
```

Prevents wasteful 50+ node graph clones on idle frames (dominates frame time at 60 Hz).

### Recovery Snapshot Debouncing

```rust
// Only write when mutation_gen changes AND no value gesture in progress
if self.total_mutation_gen() != self.last_recovery_mutation_gen {
    // Check for ongoing user interaction
    if !ctx.input(|i| i.pointer.any_down()) && !ctx.wants_keyboard_input() {
        maybe_write_recovery_snapshot();
    }
}
```

Prevents thrashing on every frame while keeping crash recovery functional.

### Theme Application Caching

```rust
// Skip egui style walk when theme/contrast hasn't changed
if self.theme_applied_for != Some(key) {
    crate::settings::apply_theme_and_contrast(ctx, &self.settings);
    self.theme_applied_for = Some(key);
}
```

`apply_theme_and_contrast()` walks the entire egui Visuals tree — caching avoids O(n) work every frame.

---

## Sub-patch Editor Sync Protocol

### Outer→Inner Sync (on editor open)

1. Clone outer canvas snarl into `UiSubPatch.snarl`
2. Create new `Canvas` with cloned snarl
3. Set `canvas.is_inner = true` to suppress inlet/outlet context menu
4. Derive nested view salt from parent salt + node ID

### Inner→Outer Sync (on editor close)

1. Compare `inner_canvas.mutation_gen` against `last_synced_parent_gen`
2. If unchanged, skip clone entirely (common case: user didn't edit)
3. If changed, clone inner snarl back into `UiSubPatch.snarl`
4. Bump outer canvas `mutation_gen` to trigger parent editor sync

### Cross-Boundary Clipboard

```rust
// App-level clipboard shared across all canvases
app_clipboard: Option<ClipboardData>,
app_clipboard_from_inner: bool,  // Track paste source for priority

// On paste: prefer inner canvas clipboard if user just copied inside editor
if self.app_clipboard_from_inner || canvas.clipboard().is_none() {
    if let Some(ref cb) = self.app_clipboard {
        canvas.set_clipboard(cb.clone());
    }
}
```

### Clipboard Commands on the Background Menu

The canvas background menu (right-click on empty graph) ends with the clipboard's
four: **Copy selected** / **Cut selected** (greyed with nothing selected), **Paste**
and **Clear clipboard** (greyed with nothing copied). The right-click leaves the
snarl selection where it was, so Copy/Cut read it the way "Group into sub-patch…"
always has; Paste lands on `last_pointer_canvas`, which the frame keeps at the
pointer, so it arrives on the point clicked. Cut is `copy_selected_for_share` +
`push_undo` + `delete_selected_with_rewire` — the same as Ctrl+X.

```rust
// viewer::show_graph_menu raises requests; Canvas::show() acts on them, after the
// viewer's `show` pass and off the same snarl id the keyboard path uses:
if viewer.copy_request { self.copy_selected_for_share(&selected, &ctx); }   // Ctrl+C
if viewer.cut_request  { self.cut_selected_for_share(&selected, &ctx); }    // Ctrl+X
if viewer.paste_request { self.paste(); }                                   // Ctrl+V
if viewer.clear_clipboard_request {
    self.clear_clipboard();            // clipboard = None, clipboard_gen += 1
    self.pending_clear_clipboard = true;
    ctx.copy_text(String::new());      // drops the OS sentinel a copy left
}
```

Clearing is app-wide, because seeding is: a canvas that keeps a copy pastes it,
and an inner editor seeds from `app_clipboard` the moment its own clipboard is
empty. `main_window` / `subpatch` take `pending_clear_clipboard` to
`FlexInputApp::clear_all_clipboards()` — shared clipboard, every tab, every open
editor. `clipboard_gen` advances on a clear as it does on a copy, so the app's
"did the user copy this frame?" check never mistakes a clear for a same-size copy.

The graph's Ctrl+C / Ctrl+X leave the sentinel string `__flexinput_nodes__` on the
OS clipboard: egui-winit reports no paste event at all for an empty clipboard, and
the canvas reads its own `ClipboardData`, never that text. "Clear clipboard" blanks
that sentinel with it — nothing is left to paste, and a Ctrl+V landing in a text
field is given empty text rather than the sentinel. (A later copy writes the
sentinel again, so Ctrl+V keeps working for nodes.)

Keyboard shortcuts are gated on `ctx.wants_keyboard_input()`: while a text field
(module name, value pill, search, JSM editor, a panel's field) holds the keyboard,
Ctrl+V / Ctrl+C / Ctrl+X / Delete / Ctrl+Z belong to that field, not to the graph.

---

## Device Pool Management (`devices_pool.rs`)

### SharedDevicePool Structure

```rust
pub type SharedDevicePool = Arc<Mutex<Vec<Box<dyn VirtualDevice>>>>;
```

Same device instance reused across all tabs. Membership reconciled on:
- Workspace restore (startup)
- Patch load
- Tab close (prune orphaned devices)
- Every frame (catch new sink nodes added via drag-drop)

### Device Lifecycle

```rust
// Create path
device_ops.tx.send(DeviceOp::Create { device_id })
    → worker thread → HIDMaestro helper IPC → device created

// Destroy path  
device_ops.tx.send(DeviceOp::Destroy { device_id })
    → worker thread → HIDMaestro helper IPC → device destroyed

// Reinstall driver
device_ops.tx.send(DeviceOp::ReinstallDriver)
    → worker thread → elevated helper binary → driver reinstall
```

### Failed Device Tracking

```rust
failed_device_ids: HashSet<String>,  // Suppress per-frame retry spam

// Clear failed set when node is removed from canvas
self.failed_device_ids.retain(|id| needed.iter().any(|n| n == id));
```

---

## HIDHide Integration (`app/settings_window.rs`, `hidhide_toggle.rs`, `crates/devices/src/hidhide.rs`, `crates/hidmaestro/src/server.rs`)

The UI decides *what* to hide; the elevated helper (the app re-execed with
`--hidmaestro-helper`) writes the driver, so the mask needs the password only while
it is applied and is undone at teardown. `app/hidhide_ui.rs` is the HidHide window
(the whitelist editor), `hidhide_toggle.rs` the eye button on a device card.

### Reconcile Flow (`app/settings_window.rs`)

Called every frame; real work only when something changed:

```rust
pub(crate) fn reconcile_hidhide(&mut self) {
    // 1. Due gate: an explicit dirty (eye toggle, startup, settings change), a
    //    device plug/unplug (order-independent hash of the connected ids), else
    //    every 750 ms to catch patch-wiring edits.
    // 2. Refresh the session caches from the live device list:
    //      hidhide_vidpid_cache: device id → (vid, pid)   (never evicted)
    //      hidhide_gone_since:   device id → when it left enumeration
    //    Pads with nothing to mask stay out of them: MIDI, the XInput/XUSB face of
    //    Xbox pads, and Joy-Con 2 — that one is read through FlexInput's own hidapi
    //    transport, so masking it hides the pad from FlexInput as well.
    // 3. Targets: (vid, pid, keep-on-exit) per controller to hide → hidhide_targets().
    // 4. Bail when (active, targets) match the last apply; never spawn the elevated
    //    helper (a UAC prompt) to apply or clear an empty set.
    // 5. Off the UI thread: resolve each (vid, pid) to HID instance ids
    //    (`hidhide::instance_ids_to_hide`, slow SetupAPI) and send the apply.
}
```

### What gets hidden (`hidhide_targets`)

- **Auto rule:** every physical pad the active tab's patch wires into a `virtual.*`
  output — `remapped_physical_ids()`, walked from the canvas, not from the device
  list, so a pad that is momentarily absent is still "wired up".
- `settings.hide_originals = None` means *on when HidHide is installed*; the eye
  button on a device card writes `settings.hidhide_overrides[id]` and wins over it.
- `hidhide_block_reason()` refuses what can't be hidden: XInput pads, Joy-Con 2, a
  pad with no vid/pid, FlexInput's own virtual pads.
- A pad absent from enumeration is carried on from the session caches — the two gap
  rules below.
- One entry per (vid, pid): a second pad behind the same dongle is one target.

### The two gap rules

HidHide masks a device *node*; the device list is what FlexInput can see, and the two
go out of step whenever a node is disabled, re-bound, or drops off the bus.

| `hidhide_sticky` | how long a pad away from enumeration keeps its mask |
|---|---|
| on (default) | as long as the patch still wires it up |
| off | the first `HIDHIDE_BLIP_GRACE` (5 s) of the gap |

Both ride on `hidhide_vidpid_cache` and `hidhide_instance_cache`: while the pad is
away `instance_ids_to_hide` finds no present node, so the remembered instance ids are
what keep the blacklist entry alive — and the pad comes back masked at once instead of
~2 s later, when enumeration catches up. Dropping the mask in the middle of a gap is
not a harmless blip: the physical pad is open to a running game again alongside the
virtual one, and the pad's return reads as a fresh hide.

### The first hide replugs (`server.rs` → `orchestrator::replug_devnode`)

HidHide stops programs *opening* a device; a program that already has it open keeps
reading. Steam opens a Steam Controller puck the moment it can see it, so the first
hide of a Steam Controller is followed by a software replug of each node it hides —
disable the devnode, re-enable it (the reorder watchdog file re-enables it if the
helper dies mid-cycle), which closes every handle; the hide then admits only FlexInput.
That is why a Steam Controller on a puck visibly disappears once, right after it is
hidden.

No other pad gets that cycle. It was tried on a wired DualSense and it does not come
back: the disable and the enable both answered `CR_SUCCESS`, Windows left the node
started with problem code 0, and the pad never re-appeared in any program's list until
it was unplugged — with the escalation below already in place (§8 of
`DEVICES_REFERENCE.md`). So a pad the cycle is not known to reach is masked and left
physically alone, and the app asks the user to re-connect it, because the mask only
binds from the next open onwards.

The replug takes the pad out of enumeration for a second, so "the first time it hides
it" is measured per *hide*, not per *apply*:

- `HidHideApplied::cycled` — the ids this helper has already replugged, for the whole
  session. One pad is cycled at most once per FlexInput start: de-selecting it and
  selecting it again is the same pad, not a fresh grab by anyone, and a second cycle
  only makes it vanish a second time (and restarts whatever its re-arrival triggers).
  The next FlexInput start, and so the next helper, is owed a fresh cycle.
- `ids_to_replug()` — physical `HID\…` nodes only, and only a Steam Controller's
  (`cycle_reaches_this_pad`, the `0x28DE:0x1302..=0x1305` ids `instance_ids_to_hide`
  already keys on): those are what HidHide masks, cycling a `USB\…` composite parent
  would take every interface under it down with it, and no pad outside that range has
  ever survived a cycle.
- `ids_needing_a_hand_replug()` — the other half of a fresh hide: masked, not cycled,
  handed back to the app as `hand_replug` so it can ask the user for the re-connect.
  Excludes ids already in `cycled`, so the ask does not repeat every apply.
- `HIDHIDE_BLIP_GRACE` — the app keeps the mask over the gap, so the pad's return
  needs no apply at all.

The cycle is then **checked**, because a node left not running is a controller every
program believes was unplugged for good — including FlexInput, whose own reading
handle sits on that node:

- `replug_devnode` returns a `CycleReport` — the rung that worked, one traced line per
  rung with the CfgMgr32 code Windows answered, and how the node reads at the end —
  rather than a bool. `revive_into` escalates: clear the disable → ask the nearest
  ancestor still in the tree to re-scan its children (`CM_Reenumerate_DevNode`) → cycle
  the **interface** node the collection sits under (`USB\…&MI_03`), which is what
  plugging that one interface out and back in amounts to → take the node's subtree out
  outright (`CM_Query_And_Remove_SubTreeW`) and re-enumerate its parent, which is the
  strongest thing software can do to a device that is still physically attached. This
  ladder was built for the wired-Sony case and measured against it: it changes nothing,
  because Windows reports every rung successful while the pad is gone — which is why the
  cycle is now limited to the Steam Controller rather than escalated further.
- The node lookup in the recovery is `CM_LOCATE_DEVNODE_PHANTOM`, not `NORMAL`. Taking
  a wired composite's HID child down can leave it *phantom* — remembered by Windows,
  gone from the tree — and a NORMAL lookup cannot find such a node, so every attempt to
  re-enable it reported "no such device" and the pad stayed gone until the cable was
  moved. That is the difference between "disabled" and "gone", and it is why the last
  escalation step exists.
- `devnode_needs_help` gates the retry: Windows still knows the node and it is not
  running. A pad that was unplugged or switched off has no node to find, so it is left
  to come back on its own. The retry runs on later applies and at teardown, and only for
  ids in `cycled` — a node the user disabled by hand is never re-enabled behind them.
- The replug is skipped unless HidHide read back the whitelist entry for FlexInput's
  own exe. A hide without the app in the whitelist leaves already-open handles working,
  while a replug would close them and bar the reopen — the app locking itself out of
  the pad it just hid, silently.
- The apply's reply carries `cycled` (the nodes it replugged), `stuck` (the ones no rung
  restored) and `hand_replug` (the pads it masked without touching). The app acts on all
  three, because only the app is the program that reads the pad: `stuck` and
  `hand_replug` are reported at once, and a `cycled` node is believed only once the pad
  is back in the device list some 8 s later (`poll_hidhide_replug`, `poll_hidhide_cycled`,
  counting by ids and skipping FlexInput's own virtuals, which share the pad's ids).
  Either way out puts a 3-second notice (`chrome::draw_notices`, `NOTICE_LIFETIME`) asking
  for a physical replug, and the helper log carries the tree before and after each cycle
  (`devnode_chain_text`) plus the ids it masked without cycling.
- The connect-time gyro measurement does not start on a pad that is on its way out.
  `reconcile_hidhide` notes a Steam Controller newly under the mask (`note_takeover`,
  `TakeoverWatch`) and the warm-up prompt for that pad starts in its **waiting stage**
  (`warmup_overlay::Takeover`, `Match::waiting`): the card says "Taking exclusive
  control", nothing is sampled or armed, and no fuse is running — the wait is ended by
  the app, not by a timeout. `takeover_stage` confirms the note from the apply's reply
  (an apply that cycled no node of this pad drops it, so a prompt never waits for a
  hand-over that is not coming), then watches for a physical device with those ids back
  in the list (`own_virtual_device_ids` keeps FlexInput's own persona out of that) and
  hands the prompt its normal stage, restarting `started` so the wait did not spend the
  fuse. Other pads get the plain prompt, plus `CONNECT_CALM` (2 s continuously present)
  so a pad flickering into the list is not measured off a half-open handle.

Without all three the loop closes on itself: replug → pad out of enumeration → the
target set is empty, so our entries leave the blacklist → Steam has the pad again →
the pad returns → a "new" hide → replug. A Steam Controller is the loudest case (see
`DEVICES_REFERENCE.md`): hiding it is a whole set of nodes, and the reader's handle
sits on one of them.

### Key constraints

- The app's `HidHideClient` handle is transient — persistently holding it blocks the
  elevated helper from opening the exclusive control device. The app opens it only to
  probe for the driver and while the HidHide window is open.
- The blacklist is **merged**: the helper drops only its own previous entries (plus
  the `keep_on_exit` ids the app hands back as `release`) and never clobbers entries a
  user set with other tools.
- FlexInput's own exe is whitelisted, so it keeps reading what it hides. The path
  written is `QueryFullProcessImageNameW` with flag 1 (the native
  `\Device\HarddiskVolumeN\…` form), the same form `process_list` reports other
  processes by, so both sides of the UI's comparisons agree. The helper only checks
  that HidHide **read the entry back**, which proves the IOCTL took, not that the
  driver will match the entry to this process — a hide without a matching entry is
  still harmless while handles stay open, so what the check protects is the replug. HidHide's
  per-app whitelist does not retroactively open handles a process opened before it
  was whitelisted — that is the "reads nothing, with no error" case the Steam
  Controller reader handles by opening again.
- Teardown undoes what the helper applied, except `hidhide_keep_on_exit`.
- Linux runs the same rules through `crates/devices/src/linux_hide.rs` (pkexec; it
  keeps nothing hidden past exit).

---

## Process List & Auto-Switch (`process_list.rs`)

### Foreground Detection

```rust
pub fn foreground_exe() -> Option<String> {
    // GetForegroundWindow → GetWindowText → FindExecutable → basename
}

pub fn foreground_hwnd() -> Option<isize> {
    // Same as above but returns HWND for focus flip-flop
}
```

### Auto-Switch Logic

```rust
// In update(), when auto_switch is enabled:
if let Some(fg_exe) = foreground_exe() {
    if fg_exe != self.last_fg_exe {
        self.last_fg_exe = fg_exe.clone();
        if let Some(idx) = tabs.iter().position(|t| 
            t.bound_exes.iter().any(|b| b.eq_ignore_ascii_case(&fg_exe))
        ) {
            set_active_tab(idx);
        }
    }
}
```

### Focus Flip-Flop (Pin Feature)

When user toggles always-on-top pin:
1. Capture current foreground HWND before activating FlexInput
2. After activation, defer foreground handoff by a few frames
3. Use synthetic ALT keystroke to defeat focus-stealing prevention
4. Restore captured HWND as foreground after FlexInput level changes settle

---

## Guide Button Watcher (`guide_watcher.rs`)

Monitors connected gamepads for Guide/PS/Home button presses:
- Single press → summon config overlay (M3)
- Double-tap → learn chord for pin shortcut
- Configured via `GuideWatchConfig`:
  ```rust
  pub struct GuideWatchConfig {
      pub enabled: bool,
      pub require_double_tap: bool,
      pub chord_signal: Option<String>,  // e.g., "btn_guide"
  }
  ```

---

## Panic Hotkey (`panic_hotkey.rs`)

Global keyboard shortcut to disable all virtual output:
- Default: `Ctrl+Backtick` (unlikely to conflict with games)
- Listener thread polls for chord, raises `panic_toggle_requested` flag
- UI consumes flag each frame and toggles `panic_active`
- Panic mode forces bypass on active tab regardless of normal state

---

## Pin Hotkey (`pin_hotkey.rs`)

Global keyboard shortcut for always-on-top toggle:
- Configurable chord in Settings
- Same listener pattern as panic hotkey
- Shares `pin_toggle_requested` flag with guide button watcher
- Triggers Win32 `SetWindowPos` for HWND_TOPMOST

---

## Build Script (`build.rs`)

Embeds build-time constants into the UI crate:
```rust
// Embed app icon PNG bytes for title bar rendering
const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");
```

Also handles platform-specific resource compilation.

---

## Key Files Summary

| File | Purpose | Lines (approx) |
|------|---------|----------------|
| `src/app.rs` | Main application state, eframe::App impl | ~4,600 |
| `src/canvas/mod.rs` | Canvas wrapper, undo/redo, clipboard | ~3,200 |
| `src/canvas/node.rs` | NodeData, UiSubPatch definitions | ~400 |
| `src/canvas/viewer/*.rs` | Per-module-type viewers | ~50 each |
| `src/easy/mod.rs` | Easy mode layout coordination | ~200 |
| `src/easy/io_panel.rs` | Device picker in easy mode | ~300 |
| `src/easy/center_panel.rs` | Sub-patch body + pinned widgets | ~400 |
| `src/easy/wiring.rs` | Auto-wire device.source→subpatch→sinks | ~200 |
| `src/gamepad_nav.rs` | Game controller UI navigation | ~800 |
| `src/panels/canvas.rs` | Canvas panel rendering in main window | ~300 |
| `src/panels/virtual_devices.rs` | Virtual device list panel | ~400 |
| `src/panels/physical_devices.rs` | Physical device list panel | ~500 |
| `src/settings.rs` | Settings struct, persistence, theme | ~600 |
| `src/overlay.rs` | Info overlay viewport management | ~300 |
| `src/menu_overlay.rs` | Virtual menu overlay viewport | ~200 |
| `src/config_overlay.rs` | Config overlay (M3) viewport | ~250 |
| `src/guide_watcher.rs` | Guide button monitoring thread | ~150 |
| `src/process_list.rs` | Foreground detection, HWND management | ~200 |
| `src/device_ops.rs` | Background device lifecycle worker | ~300 |

---

## References

- Main app entry: `app/src/main.rs`
- eframe App trait impl: `crates/ui/src/app.rs` (FlexInputApp::update)
- Canvas rendering: `crates/ui/src/canvas/mod.rs` (Canvas::show)
- Snarl library: `vendor/egui-snarl/src/lib.rs`
- GPU loss handling: `vendor/egui-wgpu/src/renderer.rs`

---

*Last updated: 2026-07-30*  
*Blueprint version: 1.0*
