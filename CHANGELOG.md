# Changelog

All notable changes to FlexInput are documented here. This project adheres to
[Semantic Versioning](https://semver.org/).

## [0.19.0] - 2026-12-22

### Added

- **The connect-time gyro neutral measure is yours to keep.** Settings →
  Controllers ends with **Gyro neutral at connect**: a checkbox and a slider.
  The pad that joins and is asked to lie flat — the measurement that becomes
  its static calibration, and its point on a warm-up profile's cold→warm curve
  when its model has one — can now be turned off entirely: no prompt over the
  game when a controller connects, and no calibration taken from it. The pad
  joins on its saved calibration; *Calibrate Gyro* and *warm-up learn* stay
  available by hand. The slider sets the prompt's **lay-down countdown**, 3 to
  20 seconds (3 by default): the time the prompt counts down for the
  controller to be put on the table once it connects. The countdown is only
  for that detection — the moment the pad is felt lying still it stops, and
  the gyro measure itself runs its fixed 3 s of flatness to the end, however
  late in the countdown the pad went down. A pad that is never laid flat
  within the countdown gives up and the pad joins on its saved calibration.
  Unticking mid-session cancels a
  prompt running at that moment, releases the pad's gated gyro, and drops the
  live warm-up model measured this session, so ticking it back asks afresh.
- **Copy, Cut, Paste and Clear, on the canvas.** Right-clicking empty canvas - the
  menu that adds a module - ends with the clipboard's four: **Copy selected** and
  **Cut selected**, greyed while nothing is selected, then **Paste** and **Clear
  clipboard**, greyed while nothing is copied. The keyboard's commands, taken where
  the pointer already is: the right-click leaves the node selection alone, as it
  always did for "Group into sub-patch…", and Paste lays the copied cluster down on
  the point clicked - not wherever the pointer had wandered by the time Ctrl+V was
  pressed. Cut copies and then removes, bridging wires past the modules it took out
  the way Delete does, and comes to the keyboard as **Ctrl+X**. Clearing is the
  app's, not one canvas's: the shared clipboard and the copy every tab and every
  open sub-patch editor is holding go together, so a cleared canvas is not seeded
  straight back with the same modules. The sentinel a copy leaves on the OS
  clipboard - the text egui-winit needs there before it will report a paste at all -
  is blanked with them, so a Ctrl+V in a text field is handed empty text in place of
  that string.
- **The mappings preview: the pad as it is wired right now, over the game.** The
  **Mappings** button in the title bar's Panic strip - or **Home + D-pad Left**, a new
  learnable shortcut under Settings → Gamepad shortcuts - puts a transparent,
  click-through overlay over the whole screen: the 3D model of the pad you are
  holding, on the same renderer and the same colours as a 3D Controller View, with a
  chip on a panel beside every input that no longer lands where the plain gamepad
  default puts it. A chip names the input in the canvas's own pin glyph and stacks
  one block per mapping wired off it, split by a rule: each block spells its own
  mapping - the card's whole chord as glyphs, an arrow, the effect - with only that
  card's settings and its own response curve, joined by a line to the part it
  belongs to; the line and the chips move with the pad as it turns and slide with
  its motion cue, not only turn with it. The pad
  turns with its own **gyro**: the pose is the 3DOF to 2D module's own integrated
  quaternion, the one its Orient-mode preview draws, read off the output it publishes
  - so drift correction, scale and reset behave as that module's already do, and a
  3DOF behind a Combiner, a Remapper, a Fork, or inside a sub-patch counts the way
  the tick runs it. The pad's pose can also be **dragged** with the mouse: the
  square hugs the model - presses near the plate's edge, over
  the game, pass through - and the drag orbits the pad about the camera's own
  axes: horizontal yaws it about the screen's vertical, so the camera revolves
  round the pad and its BACK side swings into view as the hand moves (a roll
  of the screen plane shows the same side, which answers to nothing), and
  vertical tips it over the top and under, unbounded where a camera
  orbit would die at ±90°; a double-click puts it back. The pad drawn is
  the one CONNECTED, not merely the first source left on the canvas, and a pad nothing
  names - an adapter, a generic SDL pad, whose USB ids say nothing - is drawn on the
  Steam Controller, because it is the one model with a part for every input such a
  pad publishes.
- **The preview reads on any background.** The screen fades under a radial wash -
  dark and half-opaque where the model sits, gone at the screen edges - and every
  string, the caption and the chips, is drawn on a panel in the inspector's own
  theme colours with an edge, not floating gray on the game. A leader line leaves
  the centre of the chip's inner edge, runs straight, and angles to the part
  wherever the turned model has it; chips join the side of the screen their part
  faces as the pad turns - keeping the side they had within a few pixels of the
  centre line, so a centre button at neutral does not flicker between the two
  columns as the pad drifts - and a column stacks its chips top part to top
  chip, so the lines cannot cross - and a line to a part facing away from the
  camera is
  drawn hatched and faded, the x-ray pass's own reading of "behind the shell".
  The model is drawn with the materials, colours and printed marks the 3D
  Controller View uses, plus a faint glowing CONTOUR in white: the model
  renders to an offscreen silhouette and the composite pass spreads its alpha
  a few pixels outward - a soft gradient of light fading away from the shape's
  edge, drawn behind the model, so the pad reads against a bright game on any
  colour scheme. The preview is lit by the app's own accent (the main window's
  style is carried into the overlay's viewport), clamped to the accent's pure
  hue at full brightness and 85 % saturation - the theme's colour is tuned
  for widgets on panels, and a lit chip over a game wants the pure hue - so a
  fired chip, its line,
  the model's highlight and the effect glyphs inside a fired mapping - the
  destination icons and lines, in every chip - all read in the colour the user
  picked, not the theme
  default, so what is being sent to the output shows at a glance; a fired
  leader line's halo is that accent's OWN dark tone, the
  same hue at a third of the brightness, not the black that read as a hole
  punched in the game. The clamp is the overlay's own: the header's Mappings
  button keeps the theme's accent, as any other header control has. When the patch has one on this pad's bus, its scheme, its
  look and its marks switch ARE the preview's; with none, the model's own
  `colors.fxcol` and its marks, the way a fresh 3D View shows it. And the gyro
  pose is found at any depth - a 3DOF to 2D INSIDE a sub-patch, on this pad's
  bus, poses the model: its published Orientation output is read in the snarl
  that owns it, because node ids are per-canvas and reading an inner module from
  the top canvas answers with an unrelated node and no pose at all.
- **The chips read like the canvas, across a room.** Each chip stacks one
  section per mapping its input is part of, split by a rule, and each section
  shows only what belongs to its own mapping: the header spells that card's
  chord as glyphs, an arrow, its first effect; below it the card's own settings
  (a press mode that is not Down, a time gap, sustain, turbo, ⚑ activation
  gate N %; the RWS's flick zone and speed only while the flick reaches
  anything, since a flick wired to nothing is off; and no time gap on a card
  running in Analog, where the signal is already analog and the gap gates
  nothing) and where the wire TRAVELS
  after the card - a layer it switches,
  keys it maps. Where the bus finally LANDS is every pin's shared ride, not one
  pin's news, so chips stay silent about the sink behind them. A shaper card
  that carries no effect of its own - a Response Curve naming the pin - is not
  a second block: its curve folds into the mapping beside it. A digital
  trigger is the same finger as its analog pull: its takes ride the analog
  trigger's chip as sections marked *digital* - and a take wired into a logic
  module that drives nothing lands nowhere, is no mapping, and gets no block
  and no chip. A pad running the source's **Digital triggers → analog**
  bridge (opt-in on a pad with travel, forced on a digital-only one) gets the
  same treatment from the source itself: the digital press IS the analog
  trigger's travel on the bus, so the chip names the analog trigger as that
  press's destination - a bridge no card list spells. Every mapping of a
  physical touchpad - the touch, the press, the swipes, a zone card - shares
  one chip under separators, the way the trigger carries its digital half:
  on a pad with two touchpads of its own (a Steam Controller, saying so with
  the `__touch_pads` signal) the right pad keeps its own chip, and a
  two-trackpad model anchors it on the model's own right trackpad part;
  on a pad with one touchpad, the second finger's pins are that same pad's.
  The walk follows
  the signal through every shaper -
  an envelope, a response curve, a combiner, a collector, a selector, an area
  mapper, a stick rotation, a 3DOF to 2D, a JSM, an RWS, math and logic - and
  over the sub-patch borders, in an inlet and back out an outlet, to the ends
  that mean something: the layer an envelope switches (named, tinted, with
  every value that layer edits on a row of its own), mapped keys; the gyro
  readout asks where things LAND, so it says - the virtual pad a sink carries,
  by the NAME the canvas module wears, not its internal id,
  the mouse and its RWS scale. Nothing is a
  final
  destination that is really a way through: a mapping that runs into a 3DOF
  names the mouse and the pad behind it, and the walk knows the difference
  between the whole bus - the ride every pin shares through the source, a
  Remapper, a Combiner, the RWS's Device port - and a pin's PRIVATE signal:
  the wire off a Splitter's named take, a 3DOF's pose, an RWS's mouse output,
  a vector result. A bus ride continues only on a module's bus outputs (the
  RWS's mouse belongs to the stick on its Flick input - wired, or read off
  the bus as its `flick_stick` - and to the gyro rate on Rotation, not to
  every pin passing through), a pure wire curve previews only on the private
  signal flowing through it (so a trigger riding the bus never previews the
  gyro's curve), and an Automap Collector's device is named as a destination
  only when the pin is hand-wired into it on a private wire - a Combiner
  the feed, which is the whole bus, is the shared ride and stays silent. A
  chip never names the pad the bus lands on: "Pass-through → Virtual" is the
  gyro readout's line only, and the readout names only pads that can carry
  the gyro - a virtual keyboard & mouse carries keys and pointer motion, and
  a Virtual Xbox has no gyro and no IMU in its pin list, so the gyro lands
  on neither. The RWS's scale and its stick aim sensitivity are shown as
  set, at 1:1 too - they are IN USE, and a chip that hides the sensitivity
  a mapping runs at tells less than the module's body does. The
  same pin's card sections that run to the same effect fuse into one block.
  The shapes the
  card lists never spell out are mappings too, and the preview says them: a
  Splitter that takes a pin (a stick off to the mouse), a Response Curve
  shaping one pin of the bus (*am_curve_pin*), an RWS flicking a named stick,
  an Area Mapper's zone card (a touchpad driven to a stick - the builder
  stamps no device id on that module, so its claim on the pad is traced up
  the wires) -
  each earns its pin a chip, walking the one wire that carries it. A mapping
  aimed at a **Macro port** names the port the way the canvas names it - the
  display registry's name and its icon (custom SVG included), not the random
  token the wire carries - and the card follows what the macro DOES: a macro
  port is no wire, it publishes to the Macro Output module, so the walk finds
  the module declaring the port at any depth and walks that output's own
  wires - a macro that switches a layer lands on the card as the layer's row.
  A **JSM
  config's bindings** are mappings the same way: the preview compiles the
  module's active tab with the engine's own parser and reads every binding -
  the trigger's buttons (chord members all ride, as any card's chord does)
  onto the destinations its steps hold (pad pins, keys, mouse buttons; a
  gyro action, a flick, a rumble, a command, a setting or a config tab as
  their own short line). The RWS Aim header's **stick→gyro** switch is a
  mapping the card lists never spell: the aim stick's rotation lands on the
  pad's own gyro, so the stick's chip says so - its effect is the gyro's own
  glyph, its Gyro Scale when it leaves 1 - the same stick the flick runs on,
  by the engine's own answer. A JSM button whose control a pad names two ways -
  a Steam Controller's three-dot button, CAPTURE on its own reports and
  Misc 1 through SDL - lands on the pin THIS pad publishes, one chip, not
  two, and a trigger no bus pin carries (motion, lean, MIDI in) rides no
  chip at all. A lean
  card's trigger is the tilt, not a bus pin, and carries no `in`: it rides
  the gyro readout's lean column, never a chip. A chord
  spells its detail once, on its first pin;
  every other pin of the chord says "in chord with" and shows the partners as
  the cards' glyphs, not the outputs four times over. A trigger's activation
  threshold rides its own row (⚑ activation gate 1 %) and gates its section's
  lighting. A pin lit on the pad lits
  its chip - a button at all, an analog pin past that mapping's own gate: the
  shape the card's curve gives the pull against the card's activation threshold,
  the card's rule and not a global one; cards without a threshold keep the
  standing 20 % / 10 %. Pad outputs
  are pin glyphs in the skin of the device the bus LANDS on - a bus arriving at
  a virtual DS4 shows Cross, not the string "btn_south", and a mouse move
  rides the mouse glyph, not a text pill - and a keyboard destination, from a
  Remapper, a Map Action or a JSM binding, rides its own keycap (the icon
  table has the letters, digits and punctuation), not the raw "key_w" - and
every pin the
  model has a part for, back paddles and touchpad included, gets its line: the
  join is a table of pin aliases against the real `.obj` stems, not substring
  hope - the SDL-fork models' `a_button` / `b_button` / `x_button` /
  `y_button` under the bus names `btn_south` / `btn_east` / `btn_west` /
  `btn_north`, and a Steam Controller's three-dot button (`btn_capture`) on
  its `misc1` part. Type is sized for the pad read from the couch (the TV case). A chip is
  a dark plate at 15 % transparency with full-brightness glyphs and text, the
  Remapper card's own look, and its leader line joins the edge of the chip
  that faces the model - a right-side chip at its left edge, not its right;
  the header row spells the mapping in one line -
  input glyph, arrow, its first output - and the rest stacks below. The
  response curve previewed on a section is the one that shapes THIS pin: the
  card's own curve, activation threshold line and all, when the card carries
  one, else the bus curve that names the pin (*am_curve_pin*), else a pure wire
  curve the signal crosses on its way. A curve naming some other pin never
  previews here: the right stick's curve shows on the right stick's block
  alone, and a digital pin - a back button - shows no curve at all. The preview
  sits on the scale the module's own graph draws - the Abs switch's 0..1 or
  -1..1, the Log/Exp squeeze, and for a curve picked on a motion pin that
  pin's view range as a fraction of full scale, so a 500 deg/s curve previews
  on 500, not on the sensor's raw 2000. Authored
  curves only, drawn on the
  scale the module authored them on, and the live dot rides the value the
  MODULE sees on its input - the calibrated, deadzoned signal the module's
  graph puts its dot on - while a card's entry-curve dot rides the card's own
  calibrated analog input, the very reading the card graph gates on, so an
  analog touchpad press walks the dot along the line with the press, not a
  0-to-1 jump. A layer's coloured bend lies over it exactly
  as the card's graph draws it while the layer is on, and the live dot rides
  THAT shape - the curve eased toward the layer's by the layer's level is
  where the signal actually runs, so the dot sits on the coloured line, not
  on the patch's resting one. The dot trails the
  curve with the graphs' standard 300 ms trail - on the graph's own scaled
  domain (the Log/Exp squeeze the module was authored with), and trailing for
  exactly as long as that graph's
  `trail_ms` says (the standard 300 ms when it doesn't). A card's gate with
  no curve previews the identity line and the gate, the card's own picture.
- **The view follows the hand.** Several pads in one patch: the header's
  dropdown lists the connected pads this patch reads (by their real names) and
  picks by mouse; without a pick, the view follows the pad whose input was last
  used - buttons at all, sticks past 20 % deflection, triggers past 10 %, and
  never gyro, accelerometer or sensor motion, so a drifting pad cannot steal
  the view by itself. The bar is the overlay's second interactive region; the
  rest of the screen stays click-through.
- **The gyro gets its own readout.** At the foot of the screen, clear of the
  model, sits the 3DOF to 2D's own orientation view - the preview its body draws,
  so the pose that is turning the model is visible beside it, with its pointer
  outputs and lean - and beside that a header saying **[gyro icon] → [output
  icons]**: every output the gyro reaches, the mouse and the virtual pads it
  passes through to, as icons comma-separated - the mouse in the pointer glyph
  it lands with, each pad in its own device icon. A patch whose gyro is a
  **JSM's** own gets the same readout on the pose that module integrates: the
  sphere, the virtual pads that can carry the gyro, and the model turning with
  it - and the list names what the config picked:
  the gyro space it aims with (Local, Player, World, Yaw+Roll, Orient), the
  RWS it runs at (shown at 1 too, the scale is in use), the smoothing off
  JSM's default, and what the gyro drives - the pointer, a stick, a stick's
  rotation. The pointer rides the pad's own heading, exactly as the 3DOF's
  does - and in **Orient** it rides the aim chart (`world_aim`), the
  mode's own position channel, where the output has actually been put: over
  the top, the pad keeps turning and the dot stays welded to where the mouse
  lands. In **World** the model is the pad as gravity holds it and the dot its
  nose - the hand's whole gesture at any tilt: a yaw at the pole circles the
  pole, while the 2D output stays World's own camera maths, untouched. When the gyro turns a stick - a JSM's `GYRO_OUTPUT = *_ROTATION` or a
  **Gyro to Stick Rotation** module riding the bus - the pane swaps the sphere
  for the module's own deflection circle - the thumb's stick, the gyro's
  stick, the arc between - and the rows say which stick and with which
  settings: the sens, the deadzone, takeover, stabilising, the relative
  return. A rotation module on the bus outranks a 3DOF used only to pose the
  model. A JSM's rows are read from the config text for DISPLAY only, the
  same tap the Tune panel's graph mark rides: the mapping itself runs exactly
  as the JSM has always run it, untouched. A pad steered purely through JSM
  is no longer a preview with no gyro at all. A pad whose gyro is only
  **reshaped** - the native gyro on the bus, an RWS with its hands on it, a
  response curve the automap laid on its axes (a vector gyro pin - a Steam
  Controller's `gyro` - as much as the scalars, which is the name the builder
  stamps), and nothing integrating an aim -
  has no orientation to draw a sphere from: the widget skips the pane, the rows
  and curves stand alone filling the card - the curve itself previewed, the
  RWS's scale named as in use - and the header lights off the pad's own gyro
  pins, the vector pin by its length. The readout speaks the pads the
  gyro can
  actually land on (a keyboard & mouse and a no-motion pad are skipped, as
  ever), and where both a 3DOF and a JSM sit on the bus, the 3DOF's space is
  the one named. Below, the list names the
  module's space the way the body does ("Gyro space: World (Pointer)"), the
  sensitivity the hand set (Real World Scale, the mouse named exactly once),
  and each pass-through as "Pass-through → Virtual" + the device icon - a
  virtual keyboard & mouse skipped, since it carries keys and pointer motion,
  never a gyro bus. A divided column on the right lists the patch's **lean
  mappings** when it has any, outputs as glyphs, and the response curve gives
  that column its width. The readout names the outputs, never the calibrated
  constants - the dots per degree, the gyro's scale, the stick's °/s and V/H
  bias are the calibration screen's numbers and the stick's own card's news.
  The preview
  draws the pad the module traces to through its sub-patch inlet - the parent
  chain the canvas passes, so the model and icon are that pad's, not the first
  one on disk. The widget grows to fit what it has to say, and the plate
  squares up above it; the card's rows run out to the plate's edge, the same
  even inset the preview pane takes down its side, so neither half trails dead
  space below the last line - and the gyro's header icon, arrow and output
  icons wear the accent while the gyro is the one turning. Leader lines that
  cross it pass behind its plate.
  One curve
  previews under the list, not a row of them: the one a layer bends, with its
  live dot and 300 ms trail. The widget is its own
  tooltip: no line runs to it, and the screen's sides stay clear for the pad's
  inputs.
- **The patch keeps running while the preview is up, so the preview can be pressed.**
  The virtual pad's output is held back from the game for as long as the overlay is
  open (the same suppression Panic mode uses, and the reason nothing you press lands
  in the game), and the pad is held from FlexInput's own window too: while the
  preview is up it does not drive the gamepad UI navigation and does not land in a
  Learn session open behind it - the preview is for pressing, not for editing.
  The graph itself is untouched: the cards fire, the layer pins
  reach the stack, and a layer turning on under your own thumb changes the answer on
  screen as it happens, with the card that wants the chord lighting its chip and its
  line in the viewer's accent. The answer shown is the one the processing thread runs,
  not the one the patch says - the layers that are on are written over the graph by the
  engine's own blend before it is read, so a mapping that exists only because a layer
  is on is drawn, and tagged with which one. The wiring is read through every
  sub-patch, the way the builder stamps the device onto the injectors inside one and
  the evaluator runs their cards, so a patch that maps everything inside a sub-patch
  shows its mappings rather than none. The caption names the pad, how many of its
  inputs are rewired, and how it is being turned. **Esc** closes it - a global hotkey,
  so it works while the game has the focus and not only while FlexInput does, and it
  is registered only while the preview is up, so a bare Escape is not grabbed from
  every window. The topology is worked out once and rebuilt only when the graph or
  the layer stack really moves - and the layer stack IS re-applied every rebuild:
  the processing thread publishes the canvas's build, while the engine writes the
  active layers over its own running copy each tick, so the preview blends the
  same layers the tick runs. A layer that adds a mapping, moves one, removes one
  or rewrites a card shows on the chips the moment it is on, not after a canvas
  edit. A **JSM** module's whole mapping set - its config text's bindings - is
  read pin by pin, compiled by the engine's own parser, chords and all. A stick
  direction (`LUP = W`) rides the bus's one stick pin and shows its own glyph:
  every direction-of-stick-to-key mapping draws the stick pushed that way,
  which the icon set already has - and lights on that direction's cone (JSM's
  eight sectors, a diagonal lighting both of its directions), not on any
  deflection of the stick.
- **The chips take you to the mapping.** A chip is clickable: it closes the
  preview and opens the editor where the mapping is actually set - and the
  section under the click is the mapping it names, so a trigger chip that
  stacks its mappings (RT's mouse click above RT's layer hold) jumps from the
  row the pointer touched, not the top one. In **Easy mode**, a mapping whose
  module is pinned on the shown preset's layout is ringed ON the Easy body -
  that exact card row, fading away within 5 seconds (the card bodies publish
  every card's rect keyed by its id, so the ring lands on the mapping and
  follows its scroll), the widget's own frame as fallback - the card's list
  scrolled to it and the layout scrolled to reveal the widget, the widget
  selected - and nothing opens. The **Digital triggers → analog** bridge, a
  source-level setting no card list spells, lands on that pad's row on the
  device's card in the Easy **I/O panel** - rung and scrolled to, the mode
  untouched. A mapping the Easy layout does not show walks
  the canvas from it: every sub-patch editor on the way opens in a window of
  its own and the Easy layout stays (only a mapping wired on the tab canvas
  itself switches the view to Advanced). On the canvas: a module pinned on the
  screen **Layout** opens the Layout with that element selected; anything else
  lands on the module - selected, zoomed to fit, and ringed (its card, fading
  over 5 s, the node as fallback). The card's node chain is the address; the
  walk is one step per frame because every sub-patch editor opens the frame
  after it is asked for, the same as a double-click opens it. The **gyro
  widget** points too: every row, header glyph, lean line and curve thumb
  carries the address of the module that implements what it names - the JSM
  for its space and RWS, the pad a pass-through rides, the activator a layer
  row switches - and a click jumps there. The plate joins the overlay's
  interactive regions, so a click over the widget reaches it instead of
  falling through into the game. A click on a **response curve**
  opens that curve: a card's entry curve expands and rings the card's
  response-curve section (the section publishes its own rect on the card-rect
  channel), and a wire curve's thumb lands on the module whose graph it is -
  the graph element when a curve's rows are pinned on the Easy layout one by
  one, never its labels or grid row.

### Fixed

- **A long layer name stays inside its mapping card.** A card aimed at a
  sub-patch's layer names that layer by the preset it lives in: "General
  purpose with Two-way LS curve v2 › Layer 1 — Toggle". A layer with an icon
  shows the icon; a layer without one shows those words, and they are far
  wider than a card. The chord row measured every chip as the 26 px square a
  pad glyph paints, so a name that wide never made the row wrap and nothing
  trimmed it: the text ran to the card's edge and the card's own clip cut it
  there, so "— Toggle" was simply gone and the preset trailed off into the
  border. Rows now measure a chip as what it paints — a glyph's square, a
  name's full width — so a wide chip takes the room it needs and a long chord
  wraps as it always should, and a name wider than a whole row is cut in the
  middle: both ends survive, so the layer and its action are read and the
  preset is what shortens. Hover the chip and it says the whole name; on a
  card whose rows open the picker, where the row is one target, the row's
  tooltip carries it.
- **A short Text module stops writing over the modules under it.** The note's
  text field is a multiline edit, and egui wants four rows of them by default,
  so a one-line label in a one-line frame still got an editable box four lines
  tall. The field's column runs far down the canvas - on purpose, so writing
  past the frame's floor takes the module another block instead of clipping -
  and nothing clipped that overflow: the invisible rows under the frame showed
  an I-beam over whatever sat below and took its clicks, so a pin there could
  not be pressed and no wire started or landed on it. Bigger fonts, and taller
  rows, widened the dead strip. The field now asks for one row and keeps the
  height the corner grip asked for through its size floor.
- **Ctrl+V puts its text in the field it was pressed in.** The canvas read the
  graph's own Ctrl+V, Ctrl+C, Delete, Ctrl+Z and Ctrl+Shift+Z out of the input
  on every frame it drew, so a keystroke aimed at text ran the graph's version
  of it at the same time: a cluster of copied modules landed behind the caret
  of a module's name box, a value pill, the Add-module search, the JSM editor
  or a panel's field (Ctrl+V is handed to egui as a paste of the OS clipboard,
  which the canvas answers with nodes), the node selection vanished under a
  Delete that was eating one character, and Ctrl+C overwrote the text just
  copied with the canvas's own clipboard sentinel. The canvas shortcuts now
  step aside on any frame egui is listening for typing
  (`Context::wants_keyboard_input`), the same gate Easy-mode undo already
  uses, and the modifier tooltip that lists them stays quiet in those frames
  rather than offering keys that are not firing.
- **RWS's native gyro aims on the axes the game names them.** The Map
  output multiplied the pad's gyro stream with the yaw gain on `gyro_x` and
  the roll gain on `gyro_z`, while every consumer calls that tuple by what
  it is - Gyro X the roll about forward, Gyro Y the pitch about right, Gyro
  Z the yaw about down. In a game aiming with its own gyro the horizontal
  and vertical lands traded places: twisting the pad round the vertical
  turned the camera nowhere (the yaw rode the game's roll axis), tilting it
  spun the camera sideways, the stick→gyro conversion flicked the camera up
  instead of round, and the 360° Gyro sweep drove the roll axis - the
  calibration that measures the game's turn-per-degree could measure
  nothing. The gains and the stick's injection now join the tuple on their
  own axes: roll → x, pitch → y, yaw → z, the V/H bias with pitch, and a
  sweep still driving its one measured axis.
- **Stick→gyro turns about gravity, not the pad's normal.** The injected
  yaw was a rate about the pad's face normal, so on a tilted pad the game's
  own fusion walked the camera round a cone: a sinusoidal climb and fall
  under any sideways travel, in the games that lay the pad's circle on the
  ground (RWS). The injection now rides the measured gravity line in the
  sensor frame - cos of the tilt's share on the yaw axis, sin's on the
  pitch - so a yaw about the vertical is exactly that at any tilt, and
  falls back to the old flat-pad rate with no accelerometer.
- **A native gyro sweep counts the raw pad.** The Gyro sweep took its
  degrees from the 3DOF to 2D's 2D motion pin, which a raw pad does not
  publish - and a native gyro patch has no 3DOF to 2D in it: turning the
  pad during a 360° sweep counted nothing (the stick circles counted, as
  they are the module's own). The sweep now falls back to the pad's own
  tuple: the yaw about the measured gravity, and the pitch about its right
  faded as the pad goes onto its side, where that axis goes singular -
  the World space's own measures, in the pad's raw rates.
- **The Combiner warns when its sort discards a chain.** Motion - gyro,
  accel, orientation - resolves as ONE unit: the first port carrying it wins,
  so a chain of modules behind a later port (an RWS Aim Map bus with its
  gains, sweeps and stick injections, behind a raw pad on the first - the
  trap this patch fell into) was dropped whole and silently: counts climbed,
  blocks fired, injections flew, and the game obeyed the raw bus none of it
  touched. The Resolution header now shows **⚠ motion discarded**, and the
  tooltip names the group, the losing port, the winner, and the two ways
  out: pin the group's rows' Port to that port, or move the port up. (The
  walk that lists each port's pins stopped dead at a Feedback Control -
  unknown to the hand-typed list of bus-shaped modules, so the port behind
  one offered nothing, Resolution listed no overlap, and the warning had
  nothing to name. That list is no longer hand-typed: a module is
  bus-shaped when its registration declares an AutoMap output, asked of
  the registry itself - nothing left to forget, and a test keeps the two
  views agreeing.)
- **A Reset retakes Orient's heading, and lands the pointer on the nose.**
  The gravity fusion measures the pad's tilt against the frame captured when
  the device connects - pitch and roll are gravity's, and gravity keeps them
  honest - but heading is the axis gravity can never measure: a pad flat on
  the table reads exactly the same turned to the wall as to the window. That
  connection frame lived forever: a pad connected on the table and picked up
  wore it, and a Reset that only zeroed the pointer's sum left the number of
  that pose standing between the pointer, the preview's dot and the pad. A
  Reset (and Panic, Set Neutral Forward, and Auto re-centre once the pad has
  lain still three seconds) now retakes the heading at the pose as it
  stands: the world frame turns about gravity until the nose faces forward,
  the model sits upright in the hand at once, and the pointer's sum starts
  on the nose there - heading 0, elevation the nose's own height - sending
  nothing of its own (the pointer is a mouse: what a Reset buys is that the
  pad's turns from here read from there). Tilt and roll are untouched, being
  the accelerometer's to hold; a nose at straight up has no heading to
  retake and is left as it stands.
- **The 3DOF preview's Orient dot rides the pad's nose.** It rode the
  pointer's chart - heading about gravity and the pad's own pitch carried
  past 90, the sums the mouse is driven by - and at the hemisphere crossings
  and over the top that chart visibly parts from where the pad points (the
  integrator carries on while the nose comes back down the far side), which
  read as a dot desyncing from a model that tracked correctly. The dot, its
  trail and the guides now ride the drawn pad's nose - azimuth about
  gravity and elevation, the pointing as the model wears it, folded at the
  crossings - the same picture World shows. The pointer's chart stays what
  it was: the sums the output streams by and Edge turn measures; dot and
  pointer part at the crossings, which is what the shaped output does on
  screen anyway.
- **The overlay toolbars' Inspector strip overflowed its panel.** The strip
  measures how wide its sections want, and the panel clamped the answer at
  seven-tenths of the screen; a selection with settings past that drew text
  outside the plate's edge. The strip lays out inline up to the toolbar's own
  width and the panel follows it, going to tabs only when the sections pass
  that.

## [0.18.7] - 2026-12-10

### Added

- **RWS Aim can lend its stick to a game that aims with the pad's own gyro.** The
  header's **stick→gyro**: the flick's snap and tracking, and Stick aim, are added
  to the `Map` bus's gyro axes at the calibrated **Gyro Scale** alone — not Real
  World Scale, which neither a flick nor Stick aim pays, and not the gyro's V/H
  bias, the stick sources carrying their own — so the game turns its own gyro aim
  exactly as far as the module meant to turn it, through the game's settings rather
  than a synthetic mouse. Needs the pad in **Device** and **Map** on to the virtual
  pad; wire **Mouse Move (XY)** into the same game as well and it moves twice.
- **The Gyro sweep circles the stick into the gyro on its own.** Choosing **Gyro**
  in Real World Calibration has the flick stick's rolling feed the gyro's yaw
  whether or not the header ticks it, on the swept axis alone: the 360° can be
  turned mostly with the stick and lined up with the wrists, and every degree the
  sweep counts is a degree the game really moved, which is what the back-solve
  needs. The prompt now says so whenever a stick is in reach — a wired **Flick**
  input or the one picked on **Flickstick in/out**.
- **The 3D viewer's X-ray colours get the preset dropdown the model colours
  have.** **class hues** is what was always drawn - every ghost the highlight
  turned by its input's class - beside three built-ins that colour the four face
  buttons the way a console family does: **xbox faces** (A green, B red, X blue,
  Y yellow), **DS4 faces** (Cross blue, Circle red, Square pink, Triangle green)
  and **nintendo faces** (an SNES's A red, B purple, X yellow, Y green). A preset
  sets only the groups it colours, so the faces can take a console's colours
  while a trigger and a bumper keep the hues that made them read apart; the
  section's new **Save…** and **Load…** put a palette of your own in the user
  models folder's `xray-presets`, where the dropdown finds it as it finds the
  model presets. A pinned viewer's **X-ray** section has the same list, per pin.
- **The 3D viewer's model is drawn anti-aliased.** Its edges were whole-pixel
  staircases, because the pad drew straight into the UI's render pass at one
  sample per pixel - the grip curves and the stick rims stepped hardest. The
  model now renders into a 4×-multisampled offscreen image that the pass resolves
  before compositing, so an edge covering three of four samples reads as
  three-quarters coverage instead of one pixel or the next. Only the model pays:
  egui's own shapes keep their feathered edges, the window's transparent-alpha
  path is untouched, and the x-ray's visibility measurement still runs on its own
  small target. **Settings → Appearance → 3D model edges** picks the sample count
  (off, 2×, 4×, 8×) and takes effect at once; **off** draws the model directly
  again, as before, which is also the way out if a driver objects to the sharper
  route.
- **The 3D viewer's light is a setting, and every plastic with it.** A new
  folded **Light and finish** section on the model module puts the key light
  where you point it — **around** and **above**, the pad's azimuth and
  elevation, fixed to how you are looking, so a pad turned by its gyro sweeps
  its sheen across itself — with **light power** for how strong it is and
  **ambient** for what a surface gets however it faces, the shadow side of the
  model. The plastic is per material, not per pad: every colour swatch now
  previews its own finish (the colour shaded by its own gloss and polish, the
  same reading the canvas gives the part) and opens a window carrying the
  colour picker beside **gloss**, **polish**, **artwork** and **print the
  pad's marks** — the picker filling the window it is given, and every row under
  it measured to fit the same width rather than hanging its value box and name
  past the frame — so the shell can
  be a glossy polished moulding while the grip
  strips stay matte rubber; **Load texture…** puts an image of your choosing on
  that material, in the model's `textures/` folder where the artwork lookup
  already reads it. The section's own finish pills set the base every material
  without one falls back to, so a patch that only ever set **gloss** still
  glosses the whole pad. Every default is what the shader used to have built
  in, so a patch that touches none of it draws exactly as it did; a pinned
  viewer reads the same settings. The highlight is antialiased against the
  mesh: the sheen is never narrower than the pixel it lands on, which is what
  stops a hard-polished shell from lighting one polygon after another and
  reading as the polygon soup a controller model really is.
- **The 3D viewer's parts take textures.** The OBJs already carried their own
  unwraps, which nothing read until now: an image in the model's folder lands on
  the part it is named for, tried as `textures/<part>.png` (the mesh file's own
  name, like `top_shell`), then `textures/<group>.png` for a whole material
  group, then `<part>.png` beside the model's `colors.fxcol`. **artwork**
  sets how much of it reaches the part's colour, and 0 turns the pass off
  entirely — nothing read, cut or uploaded. Added or changed files are picked up
  on their own; the images are uploaded with a mip chain, so they stay quiet
  while the pad turns rather than shimmering. A part whose unwrap stacks the same
  whole image on face after face (the bundled Steam Controller's shell is laid out
  that way) is flattened along its own facing instead, so a texture lands once
  rather than on every face of the part at once.
- **The 3D viewer prints the pad family's own marks on its buttons.** The same
  glyphs the mapping cards draw, on the parts that carry them: a DualSense shows
  Cross where an Xbox One shows A. A face button's vector is a letter cut out of
  a filled disc, which reads as the icon on screen but upside down printed on a
  button that is already that disc, so the mark is recovered from it and inked in
  a tone of the part's own colour, the way a real pad is printed — the triangle
  inside an A left bare and all. An icon that paints its mark OVER a plate rather
  than cutting it out of one is lifted off the plate the other way round, which is
  how a pad's home button gets its logo and the Steam Controller its three dots.
  A mark never rides the model's own UVs: an unwrap is drawn for the image the
  artist had in mind (the bundled shell's runs off the edge of its texture
  entirely), so each part is flattened along its own facing and the mark lands
  centred and upright however the mesh happened to be unwrapped. The shoulders,
  triggers and rear paddles print their TEXT, as pads do — L1 and LB and ZL, L4
  and R5, a Joy-Con's SL and SR — because the icon for those pins winds the word
  into the plate and gives nothing else back. The word is a legend and not a
  plate, and it is measured both ways: its width takes three parts in ten of the
  part's LONGER span while its height takes no more than three and a half in ten
  of the SHORTER, which is what stops a lone `L` on a bumper standing as tall as
  the whole part the way a wide `LB` never could. The rear paddles and rails —
  small parts meant to be read from across a desk — are let run to four in ten
  across and six and a half down. Off until asked for: the shoulders and triggers,
  whose parts the viewer draws large and close, and a DualSense's or a Joy-Con's
  menu pills, which carry their icon on the SHELL beside the button instead. The
  d-pad prints nothing of the family's at all, switched on or off: our arrows are
  drawings of a whole cross, not of one moulded arm, so turning its print on asks
  for a mark of your own — and the material's window says so, in the colour a
  problem is shown in, until a file is loaded. File artwork wins where a part has
  it, and **input marks** switches each material group on its own; they all need
  **artwork** above 0. A material's
  window can also be given a mark of your own — **Load mark…** puts a drawing (an
  image, or an SVG with a transparent background) in as `textures/<material>@mark`
  and prints it in that material's ink over its own colour, in place of the
  family's — and **Unload texture** / **Unload mark** take either file back off,
  so the parts fall back to their plain colour and to the pad's own marks.
- **A printed mark can be given its own ink.** **mark ink** on a material's
  window picks the colour its print is laid down in. Off — the default — the ink
  stays a tone of the plastic it lands on, light on dark and dark on light, which
  is what makes a glyph read on a black button at all. On, the mark prints in
  that colour whatever the part is: lettering the shade the pad's own printing
  uses, a legend in the accent colour of the class it belongs to.
- **A material can be copied.** Right-click a colour swatch — on the model
  module, on a pinned viewer's Inspector, or in the window a swatch opens — and
  **Copy** / **Paste** take either its colour alone, through the same clipboard
  the canvas's colour pills use so a colour can travel between a node and a pin,
  or the whole finish: colour, gloss, polish, artwork strength, whether it prints
  and its ink. And a pinned viewer's Inspector carries those swatches with their
  window rather than flat colour pills, so the finish of the pad in front of you
  is editable where you are looking at it.
- **A colour preset is a whole set of materials.** **Save…** on the model
  module's **Colours** section now writes every material's finish beside its
  colour — **gloss**, **polish**, **artwork**, whether it prints, and the print's
  ink — into the same `.fxcol` file, as a `"<group>@finish"` array alongside the
  plain colour entry it always wrote; the preset dropdown, **Load…**, and a pinned
  viewer's Inspector read them back through the same wholesale assignment, and a
  pin's own **Save…** writes the set that pin draws, its module's finishes and its
  own overrides together. The pad you saved is the pad you get back: a glossy
  shell stays glossy, a trigger whose legends print in an ink of its own keeps
  them, and nothing has to be dialled in again group by group. The trade-off is
  the point: a preset pins every material it fills, so **Light and finish**'s
  model-wide pills stop reaching those groups until the colours are **Reset** or
  a material's own window is opened on them — while a hand-written file naming
  only colours, the older shape (and the built-in **gray** preset), leaves every
  group on the section's base exactly as before.
- **A model's own palette can author its materials.** `colors.fxcol` reads
  `"<group>@finish"` beside the colour entries it always had, so a bundled or
  downloaded model can ship the plastic it is really made of rather than the flat
  shading this viewer assumes: a shell polished instead of matte, face buttons that
  print their legends, legends in an ink of the author's choosing. A field the
  entry leaves out keeps the default for that group, a group with no entry draws
  exactly as it always did, and the family's printed-marks switch still decides
  what a model prints when its palette says nothing — with **artwork** above 0,
  which is what lets a mark reach the part at all. A patch's own per-material
  overrides outrank the model, and the **Light and finish** pills outrank it too,
  but only once one of them has actually been moved: a pill nobody touched is the
  program's stock value rather than a decision about this pad, so it no longer
  flattens a model that shipped its own plastic. The bundled Steam Controller's
  palette takes this up — polished plastic throughout, faces and rear paddles
  printed, shoulders, triggers and d-pad left bare — and the Switch Pro's palette
  is re-tuned in colour alone.
- **A JSM's Tune panel shows the gyro space it aims with.** A collapsible
  **Gyro space** section under the sensitivity curve draws the pad's integrated
  pose on the same orientation sphere a 3DOF to 2D's preview uses - the gimbal,
  the pad's own icon turning on it, the pointer riding the pad's heading as the
  3DOF's does. The pose is the node's own: the config integrates the gyro
  for its aim, and that quaternion rides out on a trailing output beside the
  speed the curve's mark reads, so the sphere turns with the pad, through every
  reshaping the gyro meets on its way in. With `GYRO_SPACE = ORIENT` the pointer
  rides the aim chart beside the pad — heading the pad's turns about gravity,
  elevation carried past ±90 over the top — the mode's own position channel,
  where its mouse lands. The pad's picture is the 3DOF
  preview's own choice, on the same params: **icon**, **outline** or the pad's
  **3D model**, and the model's opacity. Collapsed by default: it is what you
  open to watch the aim, not what you tune.

### Fixed

- **JSM `GYRO_SPACE = ORIENT` now lands the pointer on the nose, over the top
  included.** The mode's axes are a camera's AIM — position increments the
  nose-following camera pays out — but they ran through the whole rate pipeline:
  the smoothing window, the cutoff, the deceleration brake and the speed ramp
  each bend a delta stream off the path it traces, and near the poles the camera's
  deltas spike by its cap's division, where the bend is worst: pitch up curved
  into side and clipped. Now Orient's deltas pass through, scaled only by the
  flat `GYRO_SENS`, the pointer stops the instant the nose stops, and a turn
  about a raised nose leaves the heading where it was — the mode's whole promise,
  with no Reset needed. Every other space keeps its shaping.

- **Orient's pointer can no longer part from the pad, on either module.** The
  camera behind `Orient` (3DOF to 2D) and `GYRO_SPACE = ORIENT` (the JSM module)
  integrated a heading of its own from the gyro, with gravity holding only its
  pitch and no absolute reference for the heading at all: every tumble left the
  mouse further from where the pad pointed, the preview's model agreeing with
  the pad and the cursor's own trail lying about both, and only an orientation
  Reset brought them back together. The camera is gone: the aim IS the pad's
  nose - the heading its turns about gravity add up to (World's own share, right
  +), the elevation its turns about its own right add up to (up +, carried past
  90 over the top, upside down with the pad). A heading of turns is not an
  azimuth, so it has no singularity at straight up: a right stick turn sends the
  pointer right at any pitch, inverted included; a twist about the raised nose
  moves nothing; no cap, no debt, no drift, no reset. Auto re-centre takes the
  pose as it stands for the neutral reference, at once, and sends nothing: the
  pointer is a mouse, and a re-centre that steers it is the desync this mode is
  here to end - the ease-in a Reset pays belongs to steering, never to a
  pointer's aim. The preview's dot, its trail and
  the mouse all ride the same numbers, so they cannot disagree.

- **The preview chip's arrow stood on its input icon.** The glyph's own galley
  is wider than the arrow, so the centred "→" grazed the chord's last icon
  while the effect kept a full gap after it. The arrow now sits 7 px clear of
  both sides, in the chip headers and in the gyro widget's header alike.

- **A pad lit by its own LED swatch now lights the 3D viewer's strip.** The strip
  relays the bar's colour - added into its plastic and burned in as an emissive -
  but the only colour it could ever see was one the patch or a game routed back
  through the AutoMap feedback bus. The default set on the device card goes
  straight from the I/O thread to the pad and never rides that bus, so a
  DualSense glowing its swatch's blue drew a bare grey strip. The displays now
  fall back to that default for any bar the bus leaves silent, per device, in the
  same precedence the I/O thread already sends the hardware with: a driven bar
  still wins, a pad with no default keeps the strip its plastic colour, and a
  DualShock 4 gets it the same way.
- **Hiding a wired controller no longer takes it away for good.** The first time
  FlexInput hides a pad it replugs it in software — disable the devnode, re-enable it —
  so a program that already had the pad open lets go of it. On a Steam Controller that
  works, and the pad re-appears by itself. On every other pad it does not: measured on a
  wired DualSense, the disable and the enable both answered `CR_SUCCESS`, Windows left the
  node *started* with no problem code, and the pad still never came back to any program's
  list — FlexInput's included — until it was unplugged by hand. A ladder of stronger
  software steps was built and tried for exactly that case (find the node even as a
  phantom, re-scan the nearest ancestor still in the tree, cycle the *interface* node the
  collection sits under, remove the subtree and re-enumerate its parent), and none of it
  helps: PnP considers the cycle a success. So the cycle now runs only on the Steam
  Controller's ids, and every other pad is masked with its device node left exactly where
  it is — the notice below is what those pads get instead. The replug is also skipped
  unless HidHide reads back FlexInput's own whitelist entry: a hide with the app not
  whitelisted still leaves handles that are open working, while the replug would have
  closed them and barred the reopen — the app locking itself out of the pad it had just
  hidden.
- **A pad FlexInput could not put back now says so.** Hiding a controller is meant to
  be invisible: the pad leaves the other programs' lists and keeps working here. When
  the software replug that closes those other handles doesn't restore the device node,
  the pad simply stops existing — in FlexInput, in games, everywhere — with no word
  anywhere about why, and only the cable fixes it. The app is the one program that can
  tell, since it is the one reading the pad, so it now checks: a node the helper
  reports it could not restore is called out at once, and a node the helper believes it
  restored is believed only once the pad is back in the device list some eight seconds
  on. Either way a short notice appears at the bottom of the window — which pad, and to
  unplug it and plug it back in — gone again after three seconds. Counting is by
  vendor/product id and skips FlexInput's own virtual pads, which carry the same ids as
  the pad they imitate, so a virtual pad standing in for the missing one is not taken as
  the physical pad having come back. A pad that was masked **without** being cycled gets
  the same notice right away, and most pads are now that case: the mask refuses the pad to
  anything that opens it from here on, but a program already holding it open carries on
  feeding the game beside FlexInput's own pad — the double input masking exists to stop —
  and only re-plugging the controller ends that.
- **Selecting a pad again no longer takes it away a second time.** The software replug
  that closes what other programs had open on a pad was owed per *hide*, and the record
  of what had been cycled was dropped as soon as the pad left the mask — so de-selecting
  a Steam Controller and selecting it again cycled its device nodes a second time: the
  pad vanished and came back again for no reason the user could see, and everything its
  re-arrival triggers ran again. The record now lasts as long as the helper does, so one
  pad is cycled at most once per FlexInput start. (The next start is owed a fresh cycle,
  since whatever opened the pad in between is a different program's business.)
- **The startup gyro measurement waits for a hidden Steam Controller to come back.**
  Hiding a Steam Controller cycles its dongle's device nodes, which takes the pad out of
  enumeration for a second or two. The connect-time measurement could begin in that
  window, lose the pad mid-measure, and leave the gyro uncalibrated after startup with
  nothing to say why. For that pad the prompt now starts in a first stage of its own —
  the same card, reading **Taking exclusive control**, with the pad's name under it — and
  only when FlexInput sees the controller back in its list does the usual "lay it flat"
  stage begin, its timing restarting from that moment. No fuse runs during the wait, and
  an apply that turns out to have cycled nothing for the pad drops the stage entirely, so
  a pad is never left waiting for a hand-over that isn't coming. Every other pad gets the
  plain prompt, which now also asks the pad to have been present and streaming for two
  seconds first, so a controller that is merely flickering into the list is not measured
  off a half-open handle. The Calibration window's own status line follows the stage
  (**taking exclusive control of it · gyro paused**).
- **A wired DualSense gets the output report its own descriptor declares.** The
  rumble, lightbar, player LEDs and adaptive-trigger effects all went out as one
  fixed 63-byte buffer, on the assumption that both Sony pads answer the same
  wired report. They don't: a decoded descriptor from a real base pad (CFI-ZCT1W)
  declares report `0x02` as 47 data bytes — 48 with the id — while a decoded
  Edge's declares the same id as 63. The buffer was therefore 15 bytes longer
  than the base pad's collection ever said it would carry, and a byte short of the
  Edge's (which hidapi pads out for us). Linux's own PlayStation driver and SDL3
  both send each pad the length it declares, so this does too, and a test pins the
  two numbers to those descriptors.
- **A pad on Bluetooth keeps its Bluetooth output report.** Which report the
  feedback goes out as used to be decided by whichever input report parsed first.
  A pad on a wireless link also streams a minimal report under id `0x01` — the id
  the wired pad uses for its full state — and Windows pads every read up to the
  collection's longest report, so it parsed and re-labelled a wireless pad as
  wired. From then on that pad was handed `0x02` reports its collection does not
  declare at all: one that reads perfectly and never rumbles, lights or clicks.
  The link is now settled when the handle opens, from what hidapi says the device
  is attached to, and only a `0x31` report — which no wired pad sends — may move
  it.
- **A pad that gets no feedback says why in the log.** Everything that could
  explain "no haptics at all" was silent in a release build: the write's return
  value was thrown away, a raw-HID handle that never opened was only mentioned in
  a debug build, and nothing said which of the wired and wireless reports a pad
  was being handed. Each pad now names the report its feedback goes out as once
  per open, a refused write is said once per pad and then at most every 30
  seconds, and a failed open names its reason with the same rate limit — that its
  motion sensors, touchpad, rumble, lightbar and adaptive triggers stay
  unreachable as a result. SDL notes once per pad when it hands a pad to the
  native reader, which is what separates "nothing saw this pad" from "the native
  reader failed on it", and a Bluetooth pad whose data-path write is refused is
  asked again over the control pipe, which is the form a link with no interrupt
  OUT endpoint uses.
- **A pinned 3D viewer's Inspector no longer breaks its own row.** The sentence
  under its **X-ray** colours was drawn as a single inline label in the compact
  Inspector, so it wrapped over a band of its own and pushed the section's
  controls apart. It reads just `X-ray colours` now, and the explanation of what
  a group with no colour follows moved into the preset dropdown's hover beside
  it.
- **A card on the trigger's digital pin now goes by its travel.** `btn_lt_dig` /
  **RT (dig)** has no magnitude of its own, so a mapping card reading it kept its
  curve and activation threshold inert: the press was the button, and backends
  like SDL fire that button the moment the trigger leaves rest - a mouse click at
  the first contact, whatever line was drawn. Where the pad reports the analog
  trigger beside it, the card now reads that travel through its curve and gates on
  the threshold, as it always has for the analog pin; on a digital-only pad (a
  Switch Pro, a Joy-Con), which publishes no analog trigger at all, the button
  stands on its own exactly as before.
- **A card's curve preview showed the raw pad, its gate reads the calibrated
  pad.** The live dot on a mapping card's Response curve graph read the device's
  unprocessed pin, while the card's curve, threshold and gate all key off what
  the patch receives: the trigger inside its calibrated range, the stick through
  its centre, radial scale and deadzone. On a pad whose triggers travel only a
  short raw range - a Steam Controller reaches ~0.1, not 1.0, and the trigger
  calibration stretches that to full - the dot sat well below the activation
  line the press had already crossed. It now runs through the same preprocessing
  the engine does, so the dot, the line and the click agree.
- **A Gyro sweep left the game's vertical live.** Choosing **Gyro** in the Real
  World Calibration overlay drives the game through the pad's own gyro, and it
  drove every axis at the base scale, while a Mouse or Stick sweep drives only the
  axis it measures. So the 360° was a turn you could not keep level: tilting the
  pad the least bit to line up halfway round looked up at the ceiling with it. The
  gyro's gain is per axis now, off-axis zeroed, like the outputs - the 360° (yaw)
  leaves pitch and roll untouched, and the ↕180° (pitch) is the same the other way.
- **Stick aim ignored the calibrated stick rate.** Its turn rate at full tilt came
  from `max_rate_dps`, a leftover of the `stick_rate` input mode that no control
  sets any more, so it was a fixed 360 °/s whatever you dialled. The module's
  **Stick °/s** is the game's turn rate at full stick and normalizes the deflection
  right after it, so wired to a virtual stick the two cancelled out and the pill
  changed nothing you could feel in game. One calibrated rate now serves all three
  ways the stick turns the game - the Stick output's normalization, a bound turn
  paid out as deflection, and Stick aim's full-tilt rate, times its **Aim ×** - so
  tweaking either shows up at once while you hold the stick out.
- **The accent dot on a card's Response curve section sat on the title.** A card
  carrying a custom curve or threshold marks its section header with a dot, drawn
  at a fixed 96 px into the row - right over the "Response curve" label, which is
  wider than that. It now sits on the header's right edge.
- **A trigger bound on Choose works on a pad that has no trigger travel.** A Switch
  Pro's (or a Joy-Con's) ZL/ZR are buttons, not pressure-sensitive axes. Read
  through SDL or the raw-HID layout the pad still reports an analog trigger, at 0
  or at 1; read through FlexInput's own Bluetooth dongle, or through gilrs, it
  reports only the digital button, and `left_trigger` / `right_trigger` never
  reach its bus at all. So a card bound to **L.Trigger** / **R.Trigger** - the only
  trigger names Choose's Gamepad tab offers, and the names every generic preset
  uses - read a pin that was never published and never fired, while the **Digital
  triggers** override that is always on for these pads only ever drove a virtual
  pad's AutoMap sink. That override now runs at the source as well: the button
  stands the analog pin in, a press reading as a full pull and rest as a trigger
  at rest, so a card, a curve, a Splitter or a Collector all see a trigger on every
  transport. The pad's own digital pin is untouched and still mappable, the override
  is carried onto the graph from the pad's slug rather than waiting for its toggle
  to have been drawn once, and a Response Curve can pick that trigger too.
- **A Switch 2 Joy-Con's ZL/ZR could be mapped as buttons only.** The device crate
  knows these halves have no trigger travel, so Easy mode forced the **Digital
  triggers** override on for them; the UI's slug list - which the graph build and
  the Advanced device header both read - missed `joycon2_l` and `joycon2_r`, so a
  pad whose controls were only ever opened in Advanced mode found the override
  opt-in, defaulted off, and its ZL/ZR never reached an analog trigger anywhere.
  The two lists are now the same list, with a test holding them against each other.

## [0.18.6] - 2026-12-07

### Added

- **Layers: analog activation.** A mapping card in **Analog** press mode that
  targets a layer's **Hold** pin (`layer:{id}`) now carries the live deflection of
  its input — a stick, a trigger — onto the pin, and the layer *blends in* by how
  far that input is pushed: half the pull gives a layer half of every numeric
  setting it changes (gyro speed, deadzone, sensitivity, …), sliding back as the
  input returns, instead of the layer snapping on at a fixed threshold. The
  **Toggle** / **On** / **Off** pins stay digital (a press latches, a nudge does
  not), and a setting that isn't a number — a switch, a word, a curve, a card
  list — flips with the layer at half way on. A pad walking at a trigger's half
  pull, a layer of aim smoothing that deepens as the trigger sinks: all analog
  now. The canvas **previews the blend live**: a module shows its value part way
  changed at the level the engine runs with, and the engine publishes each
  layer's live level (`active_layer_levels`) so the screen keeps step with the
  signal; an edit made on the blended value records the layer's value at full.
- **Layers: modulation mode.** A layer can shift the patch's own values instead of
  replacing them. Right-click a chip › **Modulation mode** and its chip wears a
  `Δ`: every numeric setting becomes the *shift* from the patch's value — `gain +
  2` where it read `gain = 2` — and an Analog-mode card holding it blends the
  shift in by how far it is pushed, so a layer can *modulate* a setting up and
  down by how hard you press. Enabling the mode converts the settings against
  the patch's own values and keeps the absolute values on the layer, so turning
  it off puts them back. A param the node omits (it stands at its module's
  default) takes its shift against that default, recorded on the setting, so the
  engine lands on the number the preview shows. Editing a modulation layer shows
  the value the shift lands on, so it feels like editing the real thing; the
  patch's own settings are never touched, and a saved layer carries its shifts.
  A modulation layer draws **dashed** — its chip, the module frame, and the
  controls it changes — and its dashes march while it is on or being edited. A
  tinted control carries a **mod fill**: a strip along its bottom edge with the
  patch's own value marked where it stands and the layer's blend filled in to
  where it lands (a wide range maps logarithmically, as the widget draws it), and
  a **delta chip** (`-0.8`) showing the change; on hover both the control and the
  module's badge read where the value stands and where the layer lands it —
  "rws 1 → 0.2 (-0.8)". The fill, the dashed frame and the chip all ride the
  control's **value**, not its label: a labelled pill frames its number and its
  name keeps the theme's colour.
- **A modulation shift on a knob draws from the dot it shifts.** The dial is not
  turned: its handle stays at the value the patch sets, and the layer's shift is
  drawn as a line in the layer's colour running **from that dot to where it
  lands** — along the value arc of a dial, along the track of a horizontal or
  vertical fader. The delta chip says the change; the dot says where it started.
- **Analog blends land like the widgets read them.** An int setting (a dropdown
  choice, a JSM tab) has no half state, so a layer coming on steps it through the
  whole values toward the layer's — a fifth in picks the first option, half in
  the middle one — in the engine and in the preview alike. A curve's points and
  bends ease toward the layer's by the level, so a Response Curve and its overlay,
  and the live dot riding it, slide into the layer's shape as the input is pushed;
  and a layer curve drawn from **a different number of dots and bends** morphs
  exactly too — points and bends blend as one shape over the knots of both curves,
  so the line is precisely the patch's curve at rest and precisely the layer's at
  full, sampling as the two curves' samples lerped in between. The module's own
  line stays the patch's shape and its dots stay draggable; the morph is the
  layer's coloured line, and the live dot, trail and arrow ride it — on the
  Response Curve, Two-Way, the envelope, the vector reshape and every shared curve
  graph. An edit made on a curve stays the layer's absolute shape.

- **Layers: the Layer Activator switches layers on from signals, not just
  gamepad inputs.** A new module that lists the layers of the canvas it sits on —
  the patch's on the top canvas, a sub-patch's inside that sub-patch — as one row
  per layer, each with a **Float input pin**, the layer's name in its colour, and a
  **Hold / Toggle / On / Off** picker. Driving a pin does to that layer exactly what
  a mapping card targeting its pin would: **Hold** rides the signal's magnitude (a
  dial or trigger blends the layer in part way, the same analog blend as a card in
  Analog mode), while **Toggle / On / Off** treat a value at or past 0.5 as a press.
  The rows and their pins follow the layer list on their own (a new layer gains a
  row, a deleted one takes its row, pin and wires away), so there is no `+` or `×`.
  It sits in the macro namespace like any card's `layer:{id}` pin, so the whole layer
  stack, stacking and blending are reused, and none of it leaks to a sink. **Guards
  against feedback loops**: a layer can never change the path that switches layers on,
  so the Layer Activator's rows are off-limits to layer edits, as the cards that
  already target layer pins are (they are always the patch's).

- **AutoMap Batch Math.** A module shaped like the AutoMap Splitter — you `add pin`
  the signals to work on, each as a strip on its own socket, with the bus pin on the
  header and the same MIDI…/Clear row — that applies arithmetic across all of them at
  once. The header's **Math** dropdown picks the operation (Add, Subtract, Multiply,
  Divide), and a Float wired into the module's **Value** pin is what gets applied to
  every picked signal — the pin wears the operation's glyph (`+ − × ÷`) to stay slim,
  with the full description on hover. The arithmetic runs componentwise: a stick on
  both axes, a trigger as a float, a button read as 0/1, a divide by zero reading as
  zero. Each picked signal keeps the Splitter's output port, carrying the modified
  value. A port you leave unwired publishes its modified signal onto the AutoMap
  passthrough bus, so it follows the bus downstream to a Collector, a Remapper, the
  virtual pad — exactly as the AutoMap Response Curve reshapes one pin in place; a
  port you do wire drives its port and leaves the bus that signal's original value.
  With nothing on the Value pin the module is a plain pass-through.
- **3DOF to 2D into RWS Aim: one AutoMap wire does the aiming.** 3DOF to 2D publishes
  the 2D motion of its **Out** pin on the bus it hands on, and RWS Aim takes it for its
  Rotation input when its **Device** input is wired and Rotation is not. So wiring a
  3DOF's Map output into RWS Aim's Device input aims with the pad's pointer on one
  wire, with nothing from Out to Rotation. A wire on Rotation always wins, so a graph
  steering the module from anything else — a stick, a Response Curve — is untouched,
  and the calibration widget names the pad on the Device bus when Rotation is unwired.
- **Controller 3D turns with the 3DOF module on its own.** The viewer takes the pose off
  the **Device** bus: a 3DOF to 2D feeding it poses the model with no extra wire, on the
  same quaternion its own preview draws, and a pad that publishes its own orientation (a
  Joy-Con 2) does the same. The **Orientation** pin stays and overrides: a wire there
  poses the model from whatever you like. Found through a Combiner, a Fork, a Remapper
  or across a sub-patch boundary, the way the skin auto-detect finds the pad; the motion
  cue works off an auto-fed pose too, and a pinned 3D view agrees with its node.
- **RWS Aim's mouse move rides its Map output.** Its **Mouse Move (XY)** output is
  published on the AutoMap bus as **Mouse: XY (move)** — the pin a Virtual Keyboard &
  Mouse takes — so wiring RWS Aim's **Map** into a Virtual KB/M sends it the aim with no
  wire between them. As with a JSM config's aiming, the displacement is applied once per
  tick and is not scaled by the KB/M's Mouse speed, and the X and Y axis pins are left
  alone, so a KB/M fed by both the bus and a wire does not move twice.
- **Native Gyro suppress, as a card output — with a toggle.** On Choose's Gamepad tab,
  beside Calibrate Gyro and Set Neutral Forward: while a card sends it, the motion of the
  pad feeding that card is muted on the destination it drives, so a game that aims with
  the controller's native gyro sees a pad held perfectly still. The pad's own signals are
  left alone, so a 3DOF to 2D or RWS Aim fed by the same pad keeps aiming: the mute is for
  the destination the card's bus reaches, not for the pad. **Native Gyro Suppress** mutes
  while it is sent; **Native Gyro Suppress (toggle)** mutes from one press until the next,
  as JSM's `GYRO_OFF` and `^GYRO_OFF` divide the two jobs. Remappers, Touch Zones, Lean,
  Virtual Menu and Area Mapper cards all take it, in every press mode.
- **RWS Aim: a flick stick from one AutoMap wire.** The "where it goes" row is now
  **Flickstick in/out** and carries the flick's input beside its output: a dropdown
  picks which of the pad's sticks the flick runs on — **R.Stick** (the default),
  **L.Stick**, **Pad L**, **Pad R** — read off the pad wired into the Device input,
  so the flick stick works with no wire on Flick. A wire on the Flick input is the
  flick stick instead of the dropdown, exactly as before, and **Block stick** mutes
  the stick picked (wired or not) at the source while the module goes on reading it.
  A trackpad reads as a stick: where the touch is while it counts, the middle while
  it does not.
- **A pad joins with its gyro gated until it has been laid flat.** At app
  start and at connect, every pad that streams a gyro asks for one lay-flat
  before its gyro reaches the patch: the gyro pins read zero while the
  measurement runs, so a cursor can't drift and lean mappings can't chatter
  from a bias nobody has measured — buttons, sticks and accel keep flowing.
  A pad whose model has a profile projects onto it and live compensation
  starts from the first second. A pad without one gets plain initialization
  calibration — the same 5 s flat window `start` takes, a 15 s grace, and
  the measured rest becomes the pad's gyro calibration; the prompt calls it
  calibration, not warm-up, because there is no warm-up to measure.
- **The profile follows the room.** A pad that rests at connect off its
  profile's curve — a warmer room, a winter bench — moves the whole curve to
  pass through the measurement: the axes are aligned from the first second,
  the learned cold→warm travel keeps driving the pad, and the shift persists
  in the profile. A rest further off the curve than any ambient move
  explains (5 °/s) says the profile is for a different pad: it is left
  alone, and the prompt says re-learn is advised.

- **3DOF to 2D's pointer is a pickable AutoMap pin.** The 2D motion the module
  publishes on the bus it hands on — the pointer its **Out** pin carries, in the
  same rate units — is now **Gyro 2D (XY)**, a pin of its own. It appears in every
  AutoMap picker: a **Splitter**'s *add pin*, the **Response Curve**'s list, a
  **Collector**, a **Remapper**. So downstream of a 3DOF node you can curve the
  pointer, split it off the bus, work it with Batch Math, or route it anywhere a
  stick's XY goes, with no separate wire from **Out**. No device publishes it, only
  the module, so it shows on the bus past a 3DOF; RWS Aim's Rotation default is
  unchanged.

- **Feedback Control taps every feedback pin a virtual pad publishes.** Its outlets
  were rumble and the light bar alone, so a DualSense's player and mic LEDs, both
  adaptive triggers, and the HD haptics it measures off the haptic waveform a game
  streams to it, could only be reached by wiring the virtual pad's own pins - which
  is nowhere inside a sub-patch, where there are no device pins. Every pin a virtual
  pad publishes is now a tap, so a game's haptics can be tapped, reshaped (a
  Response Curve for a different amplitude or frequency response, a Knob, math) and
  handed back through the matching inlet, at the top level or at any sub-patch
  depth. A tap on a pin the connected pad never publishes stays absent rather than
  a `0` that would hold an actuator quiet, and a Readout on a tapped pitch reads it
  on the wide scale the virtual pad measured it on, not on the destination pad's
  table. A saved node gains the new outlets after its own, so its wires stay put.

- **Feedback Control: pitch inlets that land on the pad's own scale.** Injecting a
  pitch on a `*_freq` inlet writes that pad's raw 0..1 - 80-500 Hz on a DualSense or a
  Joy-Con 2, its frequency table to 1253 Hz on a Switch Pro, 40-2000 Hz on a Steam
  Controller - so a pitch tapped off a virtual pad and fed straight back would be read
  on the wrong scale. The module now carries the channel Audio Stream Haptics already
  uses: **HD Rumble L/R: Pitch (Hz)**, its HF carrier's and the trackpads'. Each takes
  the pitch on the wide scale, the number the tap carries and what a Knob or Curve
  between them reads, and the pad plays it on its own scale, held to its ends. So a
  game's haptic tapped at 800 Hz, shaped, and handed in there plays 800 Hz on a Switch
  Pro or a Steam Controller's grips, and tops out at 500 on a DualSense, whose
  actuator cannot go higher - what a Switch Pro gains is the pitch as measured, not an
  octave the game never streamed.

### Changed

- **The Calibration window's gyro scope shows the pad's real output.** It
  drew raw-minus-static while a live warm-up model REPLACES the static
  offset; a pad whose profile sat off its true level read perfectly aligned
  in the window while its patch output drifted. The scope now draws raw
  minus the offset the engine is actually applying — the model's lerp while
  it runs, the static offset after it.
- **A manual calibration steers a live profile.** `start` on a pad running
  under a warm-up model shifted the model's curve to pass through what was
  measured (shape intact, level true) and persisted it, instead of writing
  a static offset the model immediately replaced: calibrating now corrects
  a pad, not just the file behind it.

### Fixed

- **An analog layer in modulation mode swapped its curve at half way on.** The
  blend of a list — a Response Curve's points, its bends — was gated on the layer
  *not* being a modulation layer, and a modulation layer eases its numbers while
  the curve (and the live dot riding it, and the signal it processes) jumped
  straight from the patch's shape to the layer's at half. A list is not a number:
  a shift has no meaning for it, so its setting stays an absolute in modulation
  mode and eases by the level exactly as a plain layer's curve does — engine and
  preview alike. And the morph itself was a sketch: reading the layer's heights
  off the patch's dots flattened the bends the patch had no dot between. The
  curve's points and bends now blend together over the knots of both curves
  (`blend_curves`), so the transition is seamless and lands exactly on either
  shape whatever its dots and bends.
- **A modulation shift drifted when the patch's own value moved.** The shift is
  recorded with the base it was measured from — a param the node omits is measured
  from its module's default, 1.0 for Real World Scale. The preview, the fill band
  and the delta chip read the shift against *that recorded base*, while the engine,
  arming and closing a layer read it against **the value that is there now**. Set
  RWS to 1.91 after a shift of `-0.8` was taken off the default and the control
  showed `0.2` (base 1.0 − 0.8) where the camera ran `1.11`; touching that
  control, or closing the layer after editing others, re-measured the shift off
  1.91 and stored `-1.71` — and every cycle moved the shift by the gap between the
  stale base and the live value, so the drift kept reappearing. All three now take
  the base the engine's `blend_value` takes: the node's own value, the recorded
  base for a param the node omits, and the module's default. Arming a modulation
  layer also lands an omitted param on `base + shift` rather than the bare shift,
  so closing it re-measures the shift it holds; and a control echoing the value it
  was shown back is recognised as no edit through the blend's float rounding.
- **Manual calibration did nothing on a pad with a live warm-up profile,**
  and deleting that profile left its offsets stuck on the pad. The model's
  offset replaces the node's static `gyro_offset` in the patch's output,
  so a fresh calibration was written where the engine never looked, and a
  deleted capture left its live model registered and biasing the pad out
  of reach of any calibration. Calibration now reaches the live model (see
  Changed), and deleting a capture drops every live model that ran on it.
- **3DOF to 2D hands the pad's AutoMap bus on.** Its Map output published only its
  lean cards' pins, so anything wired downstream of it saw a bus with no sticks and
  no buttons: pinning **Right Stick** on an AutoMap Splitter after a 3DOF node gave
  nothing, and a virtual pad fed through one played nothing but the lean cards. The
  bus now passes through as every other module's does, with the lean cards injected
  over it and the pins they claim marked consumed — the card owns what it maps, the
  axis and bundled stick of a claimed direction included so a virtual pad cannot
  regenerate that direction from the raw stick, and the rest of the pad flows on.
  RWS Aim's Flickstick in reads the stick off that bus, so a Remapper, Response
  Curve or lean card upstream of it is what the flick runs on.
- **A Response Curve can now pick a bus module's own pin.** The **Gyro 2D (XY)**
  pointer a 3DOF to 2D puts on the bus, and the **Mouse: XY (move)** aim RWS Aim adds
  to it, could not be picked on a curve behind them: the picker listed only the pins
  the upstream pad physically carries, so once a pad was connected the module's
  synthetic pins were filtered out (they showed only when nothing else was). A curve
  behind such a module now lists the pin it adds to the bus, alongside the pad's own
  signals - the way a Splitter, Collector or Remapper already offered it. Such a
  curve only reshapes what reaches a sink **over the bus**: a wire straight from the
  module's typed pin into the sink outranks the bus, as direct wires always do, so
  RWS Aim's body now says so next to its wiring hint.

## [0.18.5] - 2026-12-03

### Added

- **JSM Config: longer chords with `*`, and `*` mixed with `,` on one line.** JoyShockMapper's
  diagonal (`UP*RIGHT = …`) is a pair, and its chord is one button over its target; here a
  combo can be any length. `A*B*C = …` is JSM's diagonal rule all the way up: every button
  held, in any order, the last one's press completing it, and releasing any one handing the
  others their own bindings back. `A*B,C = …` mixes the operators: the `*` buttons are chords
  held in any order, and `C`'s press is what completes the chord — order is required only
  where you put a `,`. Every chord button carries its own `~` (`A~40*B~20,C~40:0`), the
  target's `~` waits for all of them, and one rank goes at the end. JoyShockMapper's grammar
  is one operator per line, so these are marked as FlexInput's own and the line explains
  them; `A,B*C` (an any-order button after a press-it-last one) is refused as the nonsense
  it is.
- **A JSM button in two diagonals, or two simultaneous pairs, pairs with whichever partner
  is held.** The dpad wheel in JoyShockMapper's README (`UP*RIGHT`, `RIGHT*DOWN`, …) and a
  rail button shared between two stick clicks now work in every press order; of the
  diagonals a press completes, the longest wins, and of those the freshest — a stated rule
  for the case JoyShockMapper leaves "undetermined".
- **Gyro warm-up: the drift a pad's gyro picks up as it warms is learned, and
  compensated live.** A cold MEMS gyro reads a turn it isn't making, and that
  bias slides for the 5–10 minutes it takes a pad to reach hand temperature —
  a `gyro_offset` calibrated on a warm pad reads as drift from a cold start,
  and one calibrated cold leans as the pad warms in hand. The Calibration
  window's Gyro section gains **warm-up learn**: start it from a cold
  controller and the prompt has it soak untouched on the table for two minutes
  (which writes the pad's cold gyro calibration as a side effect), then you
  play, and every minute it asks for 5 s flat on a table to sample the
  neutral state. When the last three put-downs agree within a few times the
  pad's noise floor the pad is warm, and the capture is saved: cold and warm
  neutral offsets, every put-down between them, and the time cold took to get
  to warm — in the app data keyed by the pad's **model**
  (`warmup_captures.json`, beside the calibration defaults), not per patch,
  because that physics belongs to the hardware.
- **A pad whose model is learned is compensated from its first minute.** At
  connect, the overlay asks for one lay-flat measurement: where the pad's
  neutral state falls between the capture's cold and warm says how warm it
  already is, and the engine's thermal model starts there. From then on the
  estimate moves every tick: the gyro past the pad's noise-floor gate, a stick
  past a tenth of travel, a trigger past a fifth mean it's in hand and warming;
  two quiet seconds mean it's at rest and cooling; the whole march follows the
  capture's time constant. The engine's gyro offset becomes the cold→warm lerp
  at that state, so the pad's calibration slides with its temperature and the
  drift is gone before the hands notice it. The Calibration window shows what
  was learned (drift, time to warm) and where the pad stands now
  (`now 43% warm`), with `warm-up re-learn` beside it.
- **Each connection gets its own profile when identical pads read apart.**
  The same Steam Controller on its cable sits slightly off the offsets it
  learned over the dongle, and FlexInput cannot tell one DualSense from its
  twin. `new profile` learns a SEPARATE capture under its own key
  (`steam_controller#2`) and pins it to this connection's device id, and the
  profile dropdown lists every saved capture by name — renameable with a
  pencil, deletable with a bin, defaulting to the pad's node name. `re-learn`
  overwrites only the capture in use, never makes one. Captures are app
  data: the calibration file's save, load and reset-to-default leave them
  alone.
- **The warm-up rides on measured temperature where the pad reports one.**
  DualSense now publishes its IMU die temperature — the signed °C byte after
  the sensor timestamp, `reserved2` to Linux, `Temperature` to every working
  implementation of this report — and Joy-Con 2 publishes `25 + raw/127.5`
  from the two bytes before its standard IMU block, read only under the
  feature mask that fills them: captures made without it, where the bytes sat
  at zero, read as absence, not as a literal 25 °C. When a capture learned a
  temperature span, the engine maps the live reading onto it, so the pad's
  state follows its sensor directly; the movement-based integrator stays as
  the fallback for pads that report nothing, and the status line shows the
  span (`learned 1.4 °/s over 4:20 · 28→36 °C`).

- **A sub-patch's layers have a place on Easy mode's top panel.** Its chips sit
  right after the Devices tab - the same ones the sub-patch's header shows on the
  canvas - so switching a layer, arming one to edit, renaming, recolouring,
  picking an icon and adding one (`+ Layer` while there are none) all happen in
  Easy mode, without the sub-patch editor. The chips take their natural width in
  the row's left slack, beside the preset bar at its usual centered, full-width
  place, and while a new layer's chip fits there the bar doesn't move. When one
  more wouldn't fit beside the bar at that width, the bar slides right, flush
  against the layout-edit and sub-patch-editor buttons, and the layers take the
  ground it gives up - the bar keeping no less than a third of the window, two
  layers' worth. The slide, the bar's squeeze, the label's giving way and a new
  pill's appearance all ease over a beat; the tab bar's and the sub-patch
  header's chips slide a new pill open the same way. Layers past the section's
  edge fade into the panel's fill, and its scroll bar reaches them.

### Changed

- **The Calibration window's header buttons are icons now.** Save, Load,
  Save as default and Reset to default were four words deep over the title;
  they are the glyphs kit's marks, with the star as the saved default —
  gold-filled when what's set now IS that default (true right after pressing
  it, the cue that pressing it again changes nothing) and a grey outline
  otherwise, and the counter-clockwise arrow putting the node back to it.
- **The warm-up controls sit in two rows.** Learn / re-learn / new profile
  fill the first; the profile dropdown and the rename and delete marks form
  the second, the dropdown sized to the buttons above — 30 px high, text
  centred, names too long for the box truncated with a … — so the two rows
  end at the same edge.
- **"Auto-calibrate when still" retires in favour of warm-up.** The hands-free
  watcher re-measured the pad's offset while it lay flat — freezing it at one
  moment's temperature, which is exactly what the warm-up model now
  interpolates through; the two would only fight over the same `gyro_offset`.
  The checkbox is hidden and the watcher inert behind one flag
  (`AUTO_CAL_ENABLED`), code and saved param kept in case it returns, and a
  pad saved with it on simply stops auto-calibrating.

- **The window's minimum width is measured, not a constant.** At the fixed
  800 pt floor the centered FlexInput title sat on top of the left cluster's
  monitor picker. The floor now comes from what the title bar measured this
  frame: the title group clears the left cluster on its left and the panic
  strip on its right, at any UI scale.

- **Updated default presets** Some elements in existing presets were updated to new style and one redundant preset was removed.

### Fixed

- **The window's upper corners resize, as the lower ones always did.**
  The frame's resize bands ran along all four edges, and the corners got a
  wider square band, native's hit-test; the title bar claimed those presses
  first - Win32's caption-move loop is modal, and it swallows the resize
  command queued behind it - so a drag at a top corner moved the window.
  The bar now yields the top edge and its corners to the frame: press one
  and the OS's diagonal-resize loop takes over, the resize cursor shows
  there, and a double-click at a corner no longer maximizes (the top edge
  still does, native's rule).

- **JSM: a diagonal works whichever way round the two buttons are pressed, and its partner
  no longer has to be bound.** A button that sits in two diagonals — a Joy-Con's SR beside
  each stick click, one D-pad direction in JoyShockMapper's own dpad wheel (`UP*RIGHT`,
  `RIGHT*DOWN`, …) — was paired only with the FIRST diagonal it appeared in, so `L3*RSR`
  fired for `RSR→L3` and did nothing for `L3→RSR`. JoyShockMapper scans all of a button's
  diagonals and matches a partner by being pressed, not by being bound; the scan now does
  the same, so a config no longer has to bind both halves of a diagonal for the diagonal to
  work. The same first-match fault hit simultaneous pairs (`L+R` beside `L+ZL`). Releasing
  a diagonal member hands the survivors their own bindings back exactly once, as JSM's
  master/slave swap does, with no diagonal re-forming underneath.

- **The preset bar's name, and the dropdown's rows, truncate when the room runs
  out.** The bar drew its title centered in its slot with no width limit, so a
  long name ran over the chevron, the star and the buttons beyond it, and the
  dropdown's rows ran under the star. Each now elides at its slot with a ... and
  gives the whole title on hover.

## [0.18.4] - 2026-12-01

### Added

- **The 3D viewer's x-ray ghosts get an outline, so occluded inputs stay apart.** A
  pressed input hidden behind the shell already showed through it, but as a filled
  silhouette with no depth ordering of its own, which collapsed exactly where seeing
  through matters most: press A and B together from the front and their ghosts are one
  blob, and a trigger's ghost beside a bumper's is the bumper's colour, because the
  highlight blends every active part toward one accent. The `x-ray style` pill picks the
  picture: `outline` keeps each ghost's own contour with a dim interior, so overlapping
  inputs stay separate shapes, and `outline + hatch` (the default) adds a marching
  screen-space stripe. Both code the input's **class** into the ghost's hue — the
  highlight's colour rotated, a trigger against a bumper at opposite hues, the four face
  buttons 90° apart — and the stripe's spacing and drift speed go by class as well, which
  is what carries the separation when a part is fully hidden and the silhouette is all
  there is. `fill` restores the old picture for a patch that wants it. The contour is the
  rim term the highlight already had: an expanded-hull outline is not available on this
  geometry (the OBJ winding isn't guaranteed, which is why the pipelines cull nothing),
  and neither is an adjacency contour (the meshes are a non-indexed soup). A grey
  highlight has no hue to rotate, and there only the shape and the stripe separate classes.
- **Three more x-ray styles, for when a contour is too thin.** A ghost drawn as a
  hairline is hard to read at a small node size, so the fill variants keep the body and
  add the cue on top: `fill + hatch` stripes a solid ghost, `fill + contour` gives it a
  sharpened glowing edge (a bright tight line on the silhouette over a broad shoulder
  behind it, additive and scaled well past the fill's own emissive lift, so it reads on
  a filled body), and `fill + contour + hatch` does both. The style numbers in a saved
  patch keep 0/1/2 as they shipped, so an old patch still opens to the picture it was
  saved with.
- **A floor and a ceiling on a ghost's opacity, so a light trigger pull is visible.** With
  the ghost's alpha tied to the part's activity, a trigger pulled a tenth drew a tenth of
  the alpha — nothing at a node's usual size. A `min … max` range slider (the same rail
  as the audio-haptics amplitude and the rumble range, under a plain `xray highlight`
  label, its two values in the hover text) sets the
  ghost's opacity at no activity and at full activity; the default 25%…60% means the
  lightest press shows and a full pull still reads harder. A release fades the ghost out
  to invisible, so a floor never leaves a part snapping to `min` and then cutting.
  Double-click the rail for the defaults.
- **The x-ray colours are per-group, and can drive the highlight too.** An
  `X-ray colours` section repeats the model-colours pill grid — a pad's icon where it has
  one, a word where it doesn't — for the ghost palette, seeded with the class hues so the
  separation is visible before you touch anything and retunable from there. Only the
  groups that are inputs are offered: a colour for the shell, the LED strip or the mic
  could never do anything. A group left unset falls back to the highlight's colour turned
  by its class, as before. `as highlights` takes those colours onto the **visible** side
  as well: a pressed group lights in the very colour its ghost wears, in place of the
  general highlight. Reset clears a pin's or the module's colours and follows the
  fallback again.
- **The highlight's own colour is a module setting, and its alpha means something.** The
  general highlight was only reachable on a pinned widget's inspector, filed under Frame.
  It is under Colours on a pin now, beside the model colours it competes with, and the
  module's Colours section gets a `highlight` swatch of its own. Its alpha is no longer
  thrown away: it caps how far the highlight bleeds onto a part's own colour, on the
  pressed parts, the touch dots and the ghosts alike, so a half-transparent accent reads as
  a hint of colour rather than a painted-over part. The device's own lightbar is exempt —
  that is the relay's colour, not a highlight the accent owns.
- **A pinned 3D viewer's Colours section gets the preset dropdown** the module's has:
  `original`, `gray`, and any `.fxcol` saved in the user models folder, applied per pin.
- **A hidden input's ghost shows through a NEARER input you're also pressing, up
  to the x-ray threshold.** 0.18.3 re-drew every highlighted visible part after the
  ghosts (a `restore` pass) so a ghost never covered a nearer highlighted input.
  From a back-ish angle that read as an active stick swallowing an active face
  button behind it — the one case where two pressed inputs have to share the
  screen. The pass is back, **scoped**: a part that is active AND measured in view
  reclaims its own pixels, so a ghost crosses an active occluder only once that
  occluder is itself obscured past the x-ray threshold, where both inputs read.
  An occluder you can see keeps a clean highlight. The shell keeps occluding,
  because it is not active and ghosting through inert plastic is the effect's
  point.
- **A finger's dot on a pad turned to the back is visible.** The dot (the mark
  saying where your finger is on a Steam Controller's trackpads, a DualSense's
  touchpad) is not a solid — it is a flat disc with one baked normal and no
  thickness. The visibility test culls samples whose normal faces away from the
  camera, so seen from behind the dot had NO facing sample at all: its fraction
  came back "unmeasurable", the latch held "visible", and it never entered the
  ghost pass. It vanished at exactly the moment its pad faced away, and showed
  through only at a grazing angle. Flat one-sided markers — the dots and the
  Steam Controller's grip-sense patches — are now measured two-sided, so the
  depth test decides and the dot reads hidden and ghosts. Its ghost also ignores
  the style and paints solid, because a flat disc has no silhouette for an
  outline to keep.
- **Paddles and rail buttons get their own colour group.** `back_side` covers a
  Steam Controller's or Elite's rear paddles and a Joy-Con's SL/SR, which used to
  share the bumpers' colour. It is offered in the model palette and in the X-ray
  colours, and its ghost gets its own hue, stripe spacing and drift so a paddle
  reads apart from the bumper it sits behind. It seeds at each model's bumper
  colour, so nothing looks different until you move it.
- **The viewer can show the pads as your patch receives them.** `calibrated` runs the
  raw device pins through each pad's own calibration — stick centring, radial scale,
  deadzone, trigger ranges, the same `PadCalibration` the engine, gamepad navigation and
  the phase tuner read — so the model lights up for the input the game actually gets.
  Off, the viewer reads raw and applies only its own radial deadzone, which is what it
  did before: a pad with an off-centre stick, or a trigger with a short travel, lit up
  for input that never reaches the patch.
- **A trigger's highlight follows an exponent of its pull.** `trigger_gamma`
  (`pull ^ exponent`, default 0.5, one curve box — drag to bend, Ctrl-click to type):
  a tenth of a lever's travel reads as about a third of the glow, because the first
  part of a pull is where it matters and on the linear scale it was nearly invisible.
  The curve drives the visible glow, the x-ray ghost's opacity and the release alike;
  the lever's own animation keeps the raw pull.

### Changed

- **A pinned 3D viewer's x-ray settings have their own Inspector section.** The
  threshold, style, opacity range, `as highlights`, the trigger exponent, `calibrated`
  and the per-group colours moved out of Frame / Display / Colours into **X-ray** — the
  same settings, one place. The highlight swatch moved out of Frame into Colours: it
  colours what's pressed, not the frame.
- **The x-ray opacity row is a plain label and a rail.** The pill wore an accent chip
  and wrote both values beside the handles, which cost a band of width to say what the
  rail already shows and crowded the row. The word `xray highlight` sits at the left,
  the rail fills the rest of the band, and the two percentages are in the hover text —
  on the module and on a pin alike.
- **A pinned viewer's colour rows say which colour is which.** The Inspector's colour
  fields — the model's per-group colours and the x-ray palette — drew a bare row of
  swatches, and the section's caption was too far away to name them. They draw the
  module's pills now: a pad's icon where it has one, a word where it doesn't, each
  beside its swatch, dropping the word only when the column gets too thin for one.
- **The curve box's tooltip says what the curve is for.** The small exponent graph is
  one shared widget, and it carried the rumble row's hover text on every caller — so
  the 3D viewer's trigger-curve row, and the audio-haptics amplitude row, both read
  about forwarded rumble. The widget now takes its tooltip from the caller, and each
  row describes its own curve: a trigger's glow over its pull, an amplitude's
  response, rumble's forwarded level.

## [0.18.3] - 2026-11-29

### Added

- **JSM on a Steam Controller: each trackpad its own, and both of them ticking.**
  `TOUCHPAD_MODE` takes `TRACKBALL [friction]` — the Area Mapper's and Touch Zones'
  ball: the pad drags the pointer while the finger is down, and a flick lets it roll
  on, slowed by the friction named after the word (0.5 to 20, 3 by default); a finger
  that had stopped before lifting lets nothing go, so aiming never sets a roll.
  `LEFT_TOUCHPAD_MODE` / `RIGHT_TOUCHPAD_MODE` set the two pads apart — a mouse on one
  and a ball on the other — each read from the bus on its own, so a `PS_TOUCHPAD` side
  really is handed downstream; the unprefixed line sets both, as it always did.
  `LEFT_/RIGHT_TOUCHPAD_HAPTICS_PRESS` tick a pad once per step of its press, pressing
  in and easing off, and `LEFT_/RIGHT_TOUCHPAD_HAPTICS_TRACK` tick as the finger
  travels, from where it landed to a pad width away, a flicked ball keeping on ticking
  as it rolls. The pace is the finger's: a travel tick enters only when the pad has
  nothing else waiting, so a sweep faster than the pad can thump drops the extra ticks
  rather than banking them up to gallop out later, as the Area Mapper's do. Each takes
  four named numbers — strength, tick density, smoothness and
  a signed curve, where a negative one runs the low-to-high ramp in reverse — and the
  template values a short line starts from; the Tune panel shows a fader per number,
  labelled `curve (L PRESS)` and the like, as the adaptive trigger's effects do. The
  ticks play on the pad their name says (`tp_l_*` / `tp_r_*`) on the additive layer, so
  the game's own trackpad feedback keeps playing beside them.

- **Touch Zones and Virtual Menu: zones get the Area Mapper's border haptics.** A zone now
  keeps the same click as an Area Mapper cell: its strength, and a tone of its own — pitch,
  length, softness — played as the finger or the pointer crosses its border, on the way in
  and on the way out, on the trackpad the finger is on or the grip motor of the stick
  steering the pointer. The setting lives on the zone, not on a mapping, so a zone with no
  mapping card clicks too, and on a split pad each pad keeps its own table, as the zone
  trees do. Thin zones are no problem: the path between two touch reports is walked, so a
  swipe over three borders gives three bumps. Landing and lifting a finger cross nothing,
  and a Menu highlight moved with Next or Previous has no path to play. Removing a divider
  hands the deleted border's haptic to the zone that survives, as a cut cell's does, and
  the row's `all zones` gives the whole pad the same setting at once. The row sits over the
  zone's mappings, where an Area Mapper cell keeps its own.

- **A card on a trackpad's press clicks at its own threshold, and can tick through the
  press.** On a Steam Controller, a mapping card reading a trackpad's press (Pad press L / R,
  or a trackpad click in the Analog press mode; a Touch Zones touch or click card with a
  threshold; an Area Mapper card going by the press) now owns that pad's click. The pad
  plays its click, as set in the Calibration window, where the card fires: at its threshold,
  and without one where the pad clicks by itself. While a card reads its press, the pad's own
  click at the calibrated point stays quiet, so a press clicks once, where it does something.
  A new threshold starts at the pad's click point, which the response curve marks with a
  dashed `click` line. An Analog card adds `ticks` under its curve: a tick at each step of
  the press, pressing in and easing off, with how many `steps` the press is cut into, a
  `soft` tone instead of the sharp click, and `stronger deeper`, a curve of their strength
  over the press. Gamepad nav reaches them all.

- **The info overlay's window can be transparent, so a capture takes its alpha.** Settings →
  Pin & overlays → Info overlay, in a window, gains `Window background`: `Colour to key out`,
  as it always was, or `Transparent` — the window filled with nothing, its widgets keeping
  their own alpha and the letterbox around the scaled screen with them. In OBS: a Window
  Capture of “FlexInput Info Overlay” with the **Windows 10** capture method takes it
  straight, with no Color Key filter to tune and no colour to dodge inside the widgets; the
  Win32 method drops the alpha and fills those parts black, so that one stays on the colour.
  The window on the desktop is see-through too, which is how the shot reads. Transparency is
  set as the window is made and can't be changed after, so switching it closes the window and
  opens it afresh, in the same place at the same size. A GPU backend that can't give a
  transparent surface says so on the setting and beside the ▣ toggle, as it does for the
  overlay over the screen.

### Changed

- **A trackpad's press runs over the sensor's whole range.** Pad press L / R read 1 at the
  force the pad clicks at and stayed there past it, so a card's response curve topped out at
  the click and the rest of the press did nothing. It now goes from a touch to the hardest
  press, the Calibration window's pressure circle, and where the pad clicks is a point on it.
  A digital card on the press with no threshold still fires where the pad clicks. Cards
  already shaped against the old scale fire and reach full later now: their threshold and
  curve want setting again.

- **Touch Zones makes a mapping the way a Remapper does.** A zone's buttons are the
  Remapper's now: `Learn gesture`, then `Learn output`, a `Stop` while either listens,
  `Choose…`, `Clear` and `Add`. Before, Learn led to a 🎮 / Choose… / Add / Cancel row of
  its own. Learn listens to what the finger does, not where it does it: a touch, a click or
  a swipe anywhere, on either of a Steam Controller's pads, goes onto the zone Learn was
  armed on. Before, the mapping went to the zone the gesture started in, and a single-pad
  module heard only the left pad. `Choose…` picks the gesture too, from a small board of
  its own (a touch, a click, a swipe four ways), then moves on to the full output board, with
  West between the two; a card's input row opens the same board to change its gesture. The
  Virtual Menu and the Area Mapper, whose zones are their own trigger, get the same row with
  a plain `Learn` for the output. A zone's touchpad mode and mouse speed moved to a row of
  their own under the buttons.

### Fixed

- **A transparent window stops filling white until something flushes it.** The info overlay's
  window (Settings → Pin & overlays → Window background → Transparent) came up an opaque white
  sheet: the vendored `WS_EX_NOREDIRECTIONBITMAP` patch keyed on transparent **+ skip-taskbar**,
  so a window that stays in the taskbar kept its legacy GDI redirection surface, which Win11
  composites UNDER the DirectComposition swapchain as white, frozen at an early creation-time
  size. Only a surface rebuild flushed it — resizing the window, or dragging it onto a monitor
  of another DPI. The patch keys on transparency alone now, so there is no surface to
  composite: the overlay window is see-through from its first frame, and FlexInput's own
  window in See-through mode — the same sheet, from the same rule — is too.

- **A Steam Controller on its puck no longer appears and disappears all session.** FlexInput
  replugs a controller in software the first time it hides it, so that Steam — which opens a
  puck the moment it can see one — lets go of the pad it already had open. The replug takes
  the pad out of enumeration for a second, and a Steam Controller is the one pad hidden as a
  SET of nodes, a puck's pad slots and the pad's own collections, one of which is the node
  FlexInput reads it through. The list of what to hide was rebuilt from the pads connected
  right now, so in that gap it came out empty and the hide was cleared: the pad open to Steam
  again, and its return then a hide for the first time again. Replug, gap, unhide, return,
  replug — the pad cycling every couple of seconds, with nothing to stop it but showing the
  pad by hand (the eye on its card). Three things close the loop: the mask now rides out a gap
  of a few seconds, so a pad that comes back was never unhidden in the middle of its own
  replug; the helper replugs an id once per HIDE and not once per apply, remembering the ids it
  has already cycled; and a Steam Controller's slot, when the disable kills its handle, is
  chased with reopens for a second and a half instead of ending, so the pad is off the list for
  less time. A pad that stays gone past the few seconds is unhidden, as before. This bit the
  pads of anyone whose settings file still pins "Keep hiding through disconnects" off: it
  shipped off by default and the file keeps the value you were given, while new installs get
  it on, and with it on the mask never dropped in the first place.

- **Area Mapper: turning the ticks up from off, and the one press mode on.** A row that grows
  when a switch turns it on took its room from the frame that started it, so the frame that
  turned it on asked for cells the row had never cut. Dragging the touchpad/trackball `ticks`
  pill off 0 — the only way in, since the value is written at the end of the row — and
  clicking `one press mode for all` both took the app down. Both rows keep their room now,
  greyed while they are off, as the analog and tone rows do, so turning them on moves nothing.

- **Area Mapper: a cell cut away carries its haptic to the cell that took its ground.**
  Removing a border merges the two cells it separated, and the merge moved the removed cell's
  mappings onto the survivor while deleting its haptic: the survivor covers that ground now,
  and its borders are where the crossing plays, so the layer lost clicks that its mappings
  still asked for. The haptic goes with the ground, as the cards do; a survivor with a haptic
  of its own keeps it.

- **Area Mapper: cutting a cell leaves the haptics their state.** A layer's state is as wide
  as its layout's highest cell id, and the bumps' own block sat behind it: cutting a cell
  narrowed the layer, and every block behind it moved a slot. The bumps' phase read a
  coordinate from what had been in front of it, matched none of its states, and the node
  stayed mute for the rest of its life — no undo, since the state is the engine's, only a new
  module. The bumps, the touchpad's motion and each layer's path now sit at addresses the
  layout cannot move, with only the PWM phases behind them, and a phase out of range starts
  the pulse over.

- **Area Mapper, Touch Zones and Menu: a card's output row opens the picker.** Clicking a
  mapping card's output row, and the gamepad shortcut for it, opened the Choose picker and
  closed it in the same breath: the watcher that ends a zone *assignment* once its node
  leaves `_tz_phase = "captured"` ruled every Touch Zones picker session, and a session
  opened on an existing card edits that card in place — it has no phase to finish, and a
  cell's card in an Area Mapper has none at all. The watcher is for the draft flow only now;
  a card edit opens and stays open until the user finishes it, as a Remapper card's always
  has.

- **Touch Zones: split pads exchange their mappings.** A pad split in two keeps a zone
  tree per touchpad, and each tree numbers its zones from the start, so zone 3 of the left
  pad and zone 3 of the right pad are different places. Migrating a mapping — "Tap a zone
  to MOVE the mappings there" — rewrote the zone and never the field, so the mapping moved
  to a zone of the pad it was already on and the two pads never exchanged anything. The
  move carries the field with it now, onto whichever pad's zone you tap. The zone list
  follows the mapping to the pad it landed on, so it doesn't look lost; a merge tap on the
  other pad lands on the survivor of the merge it was asked for, not on a same-numbered
  zone of a tree it never touched; and un-splitting the pads brings a mapping on the second
  pad home to the first, where a finger can actually reach it — left alone, it would have
  waited for a touch that never comes.

- **Touch Zones: a Steam Controller's zone gestures wear its own pads.** The gestures a
  zone answers to — a touch, a click, a swipe four ways — are picked from a board of their
  own, and they name the gesture, not a pad's shape, so that board drew them in neutral
  touchpad art: the DualSense's wide bar, on every pad. A Steam Controller's board showed a
  shape it has nowhere, since its pads are rounded squares — the very shape its own touch,
  click and swipe cells wear. The gestures are drawn in the pad's dialect now, so the board,
  a card's gesture chip and the pick preview all show the pad the zone is cut from: square
  pads on a Steam Controller, the wide bar on a DualSense, neutral art on a pad with
  neither. They follow that pad rather than the device the mapping ends at, so a zone on a
  Steam Controller sent to a keyboard still shows its own pads.

## [0.18.2] - 2026-11-25

### Added

- **JSM: rank chords against each other.** JoyShockMapper decides between two held chords by
  press order alone: with `T1,E = LMOUSE` and `ZR,E = PS_CIRCLE`, E gave whichever chord went
  down last. A rank on the line settles it: `ZR,E:0 = PS_CIRCLE` wins over any other held
  chord binding E that has a higher rank or none, in either order. Equal ranks fall back to
  the chord pressed last, and an unranked line ranks below every number, so a config without
  ranks behaves exactly as before and only the line that should win needs one. A rank orders
  lines for its own button only, and works on a modeshift too (`ZR,GYRO_SENS:0 = 2`).

- **JSM: give a chord a moment to complete.** A `~` on a chord line holds the button it sits
  on back for the other one. `ZR,E~40` makes E wait up to 40 ms for ZR, so ZR pressed just
  after E still makes the chord. `ZR~40,E` holds ZR's own binding back up to 40 ms for E, and
  skips it for that press if E comes, so `ZR = PS_R2` doesn't fire when you roll into the
  chord. A wait ends as soon as the chord is made, only waits for a chord that could still
  win, and keeps the press's own tap and hold timing; a press let go of mid-wait plays as a
  quick press. Ranks and waits combine (`ZR~40,E~40:0`). Both are FlexInput's own:
  JoyShockMapper won't load a line that uses one, and the line says so.

- **A page on how JSM Config differs from JoyShockMapper.** `docs/JSM_CONFIG.md` gathers
  FlexInput's own additions (chord ranks and waits, `@` targets, MIDI, bound flicks, the gyro
  turning a stick, `ORIENT`), how tabs and layers behave, and every JSM setting and command
  the module leaves to another part of FlexInput or doesn't run yet, with the reason.

- **3DOF to 2D: Jason mode, under Player.** Jason space, an idea of
  [GyroVibing](https://github.com/GyroVibing)'s: X is the pad's own yaw, sped up by how far its
  nose is pitched from level. Turning round with the pad tilted then reads whole, as it does
  in Player, but rolling the pad moves nothing. Player makes up the turn a tilted pad loses
  with its roll, which is one more axis to hold steady; Jason makes it up with the speed-up
  instead, so the aim is steadier. The speed-up stops at twice as fast (60°); steeper than
  that, roll makes up only what is still missing, so a turn still reads whole. Jason keeps
  its own sense of level, which turning your body doesn't tip: swinging the pad round you
  feels to the accelerometer like the nose dipping. Y is the pad's own pitch, as in Player.
  You pick it where Pitch+Yaw has its roll mix, which Player has no use for. In
  World the same place picks Orient, which no longer has a cell of its own, so the mode rows
  have four cells. Saved patches keep their mode.

- **Touch Zones: Trackball mode.** Beside Synced, Per-card and Touchpad, a zone can be a
  trackball: it follows the finger's motion as Touchpad does, and a flick (lifting your finger
  while it moves fast) keeps the pointer rolling that way at the flick's speed, as a trackball
  spun and let go would, until you touch the zone again. Lifting slowly, or after stopping
  your finger, rolls nothing, so aiming and touching the zone to stop the ball leave the
  pointer where it is. Friction sets how fast it slows down: the speed it loses every second,
  more while it's fast (0.5–20, 3 to start), so a gentle flick stops almost at once, a hard
  one rolls on for a second or two, and it always comes to a stop. A stick the zone drives
  rolls on the same way.

- **Area Mapper: Touchpad and Trackball on a touchpad.** With a touchpad as the input, a row
  under the presets picks what a cell's whole-stick and mouse outputs take: Relative (where
  the finger is, as before), Touchpad (the finger's motion, as Touch Zones' Touchpad mode), or
  Trackball (Touchpad, and a flick rolls on, with its friction, as in Touch Zones). A ball
  rolls on through the outputs that were moving as the finger lifted, and touching the pad
  stops it.

- **Haptic ticks for Touchpad and Trackball.** In both modules, Touchpad and Trackball can
  tick the trackpad as the finger moves, as a Steam Controller's trackpad does as a mouse: a
  tick every so far the finger goes, and on while a ball rolls, so the ticks come faster the
  faster it goes and spread out as a ball slows down. Off until you set their strength
  ("ticks", beside friction); then density sets how many go the pad's width (4–50, 20 to
  start) and softness turns the pad's sharp click into a rounder tone that fades in and out.
  An Area Mapper ticks with or without cards, so one there only for its haptics, the
  touchpad passing on, can give the ticks for a pointer driven elsewhere. A pad without
  trackpad haptics feels each as a short rumble.

- **Easy mode takes any patch, and shows several sub-patches as tabs.** Easy mode no longer
  says a patch is incompatible because it has modules besides one sub-patch: it shows the
  sub-patches ticked for it and leaves the rest of the patch to Advanced mode. In Advanced
  mode, each sub-patch's header has an Easy box. A patch's first sub-patch is ticked and is the
  primary, the one the Devices panel wires pads into and output devices out of, so existing
  patches look as they did. A sub-patch added beside it shows in Easy mode once ticked. With
  more than one, the row above the layout has a section per sub-patch, the primary's first,
  holding that sub-patch's own layout tabs. LB / RB walk every tab in order, from one
  sub-patch into the next. Each sub-patch can have an icon in front of its tabs' names, picked
  from its header or by right-clicking a tab. That menu can also make a sub-patch primary
  (its pads and outputs move to it) or hide it from Easy mode. While a layout is edited,
  every section has its own + for another tab, and a section's first tab, the sub-patch
  itself, has no ×. All sub-patches run whether shown or not, and the preset bar loads a
  preset into the one showing, which keeps its own preset link. The Devices panel touches
  only its own wiring: a pad or module wired elsewhere in Advanced mode stays wired, and an
  input of the primary a module feeds is listed as wired in Advanced mode, where no pad can
  take it. While a layout is edited, "duplicate" beside the tab picker adds a tab with copies
  of what's on the one showing, to swap some of it for others. To switch between sub-patches
  while the patch runs, wire them into an AutoMap
  Selector: once a sub-patch feeds one, the output devices are wired from the Selector instead
  of the primary, and follow whichever sub-patch it passes on ("from AutoMap Selector" under
  the outputs). A sub-patch left out of it, a helper beside them, never takes the outputs.
  Pads still go into the primary only.

- **Layers: sets of settings a patch switches while it runs.** Like Steam Input's action
  layers. A layer holds only the module settings it changes (a slower gyro, a different
  curve, a card's mode), and while it is on they replace the patch's own. The patch's layers
  sit in the tab bar right after Auto, a sub-patch's at the end of its header; + adds one.
  Click a layer to turn it on or off; hover it to see what it changes. Right-click › Edit
  settings to change what it holds: the modules show the layer's settings, every setting you
  change goes into the layer, and Done editing puts the patch's own back. Each layer has a
  colour (and can have an icon): while it is on, being edited or hovered, every module it
  changes is framed in that colour with a badge naming it, and the controls it changes show
  the layer's value, tinted, with the picked option or value label in the layer's colour (on
  the canvas, in pinned widgets and in a whole module pinned as a widget). Change such a value
  there and the layer gets it, not the patch. Buttons and sliders that wear the accent (a
  switch that's on, a picked option, a slider's fill) wear the layer's colour instead. A graph
  a layer changes draws the layer's curve over its own in the layer's colour: response curves,
  two-way curves (either lane), Audio Stream Haptics' EQ, stick reshape and the envelope. A
  layer changes mapping cards one by one (a Remapper's, Map Action's, Touch Zones' and
  Lean's): every card has an id now, and a layer keeps only the cards it changes, adds or
  takes away. With the layer on, the module shows the layer's cards, those it changes or adds
  framed in its colour, those it takes away struck through below the rest, and a changed
  card's curve in the layer's colour over the patch's own, dashed. The other cards go on
  following the patch as it's edited. The cards that turn layers on and off always run as the patch
  has them. Gamepad navigation edits what a layer shows into the layer, as the mouse does.
  A JSM Config tab can be what a layer turns on: right-click the tab and pick the layer, and
  while that layer is on the module runs that tab's config (a dot in the layer's colour marks
  the tab). The same menu duplicates a tab. Layers and sub-patch tabs take their icons from
  the icon set the Macro Output module uses, with a new Generic category first (A, B and
  numbers in squares); an emoji picked before still shows.
  Saving meanwhile saves the patch's own, and undo doesn't mix the two. A card turns a layer on from the Choose picker's new Layers tab: Hold
  (on while held), Toggle, On or Off. With two layers on that change the same setting, the
  one turned on last wins, and turning it off shows the other again. A sub-patch's layers
  reach only what is inside it, and travel with it in a `.fxsp` preset; two copies of one
  preset get layers of their own. The engine switches layers itself, so they work while the
  window sits behind a game. Wiring isn't part of a layer: to switch where signals go (between
  sub-patches, say), wire a Constant into an AutoMap Selector's select and let a layer change
  the Constant.

- **Joy-Con 2 rumble.** A Joy-Con 2 half now plays rumble, over the Bluetooth dongle, Windows
  Bluetooth or USB. A game's ordinary rumble arrives on two new pins, Rumble (strong) and
  Rumble (weak), played as SDL plays them on these pads: the strong motor low (~72 Hz), the
  weak one higher (~168 Hz). Both now reach the half; before, only the strong motor had a pin
  to land on. HD rumble from a game's haptics or from Audio Stream Haptics plays on the HD
  pins, its first carrier on the actuator's low oscillator and the second on its high one, at
  the pitch each carries. While HD plays, it wins over the classic motors. Strength is capped
  where SDL caps it, so nothing sent can drive the actuator harder. The HD frequency pins now
  say the range they really play, 80–500 Hz; the labels promised the Switch Pro's.

### Fixed

- **The icon picker no longer folds to one row.** A category or a search with few icons kept
  the picker one row tall; it is at least four rows now.

- **A card on Home + a button.** With Home leading one of FlexInput's gamepad shortcuts, Home
  was held back from the patch whenever it was pressed, so a mapping card on Home + B never
  fired and B went to the game. Such a chord now goes to the patch once it's held whole
  (while Home alone is held, B is held back with it, so it never reaches the game alone), and
  the Home press it used isn't replayed to the game afterwards. A shortcut over the same
  buttons still wins. FlexInput's own gamepad navigation leaves the chords of cards that
  switch layers to them too: with Y + touchpad click turning a layer on, Y no longer opens the
  Devices panel as well. Such a button still navigates when pressed alone, as it's let go.

- **Text on the accent colour reads on a light accent too.** Selected buttons, pills' labels,
  layout tabs and the Add to canvas button wrote light text on the accent whatever it was; on
  a light accent it is dark now.

- **A game's rumble through an AutoMap Selector or Fork.** A virtual pad wired after an AutoMap
  Selector or Fork gave its game's rumble and light bar to no pad at all: the Selector's
  output is a bus of its own, and the search for the pad behind it stopped there. It now goes
  back to the pad the Selector passes on, and moves with it when the Selector switches, so a
  Selector picking between two pads rumbles only the one in use. Through sub-patches into a
  Selector, the pad feeding them gets it whichever is selected. A Fork's pad gets the
  feedback of the virtual pad on the output it sends to.

- **Crashes with a Bluetooth dongle's search running.** The title-bar Bluetooth button looks
  for adapters every two seconds, and the Classic and Joy-Con transports look for theirs
  while they have none; two of those looking at the same moment could take the app down,
  in libusb's device list (an abort, or a crash reading a device another search hadn't
  finished setting up). FlexInput lists USB devices one search at a time now.

- **Touch Zones: Touchpad mode moves the pointer at the same speed at any processing rate.**
  Its motion fell back by a fixed share every engine tick, so the pointer and stick moved
  faster the lower the rate was, and with output synced to the display the rate follows the
  game's frame rate. It goes by time now, reading as it did at 500 Hz: at another rate a
  zone's mouse speed may want retuning.

- **Area Mapper: a fast swipe bumps for every border it crosses.** With a haptic on many
  rings, swiping faster than slowly skipped most of the bumps. A crossing only counted once
  the point had stayed in the new cell for 12 ms, so a ring crossed quicker than that gave
  nothing. A crossing inside the 40 ms of the last bump's pulse kept the pin up, so no new
  bump went out. And a point that jumped over a ring between two touch reports skipped it.
  Every border on the point's path counts now, as it's crossed. Bumps that come faster than
  one pulse each go out one after another, each one short, and a few at most wait. A finger
  or stick wobbling on a border still gives one bump: the next crossing counts once the point
  is 1% of the area's width away from the last. A Steam Controller plays two clicks that land
  between two of its reports one after the other, where it played only one.

- **3DOF to 2D: Orient no longer spirals up or down as you turn round.** The gyro's turn axis
  and the accelerometer's down never quite agree, so a turn about the vertical read partly as
  pitch. An accelerometer reading 0.02 g to one side, or a gyro set a degree askew against
  it, took the pointer about 3° down on every half turn (up, turning the other way), while
  the 3D preview, held level by gravity, stayed put. While the pad moves, Orient's pitch now
  comes back onto the preview's, by up to a tenth of each move, so the error can't build up.
  A still pad's pointer still never moves, and the heading is left as the gyro has it. A fast
  turn of your whole body, the pad out in front of you, stops climbing too (12° up on a half
  turn at 200°/s); a slower one can dip the pointer a few degrees for a moment, as it dips
  the preview, because the outward pull reads as a tilt. JSM Config's `GYRO_SPACE = ORIENT`
  gets the same.

- **JSM: a quick press of a button with a simultaneous binding reaches the game.** With
  `L = SHIFT` beside `L+R = Q`, letting go of L inside `SIM_PRESS_WINDOW` started L's own
  binding and ended it in the same instant, so Shift never went down at all. It goes down for
  a tap's length now. A tap binding (`L = A B`) already tapped.

- **JSM: waiting out the simultaneous window doesn't delay a hold.** A button with a
  simultaneous binding started its press when the window ran out rather than when it went
  down, so its hold came 50 ms late and a press let go between 150 and 200 ms counted as a
  tap. Hold and tap are measured from the press, as in JSM.

## [0.18.1] - 2026-11-24

### Added

- **The info overlay in a window of its own, for streaming.** Settings → Pin & overlays →
  Info overlay → In a window shows it in an ordinary window instead of over the screen: in
  the taskbar, under whatever is in front, never click-through, and filled with a colour you
  pick (chroma-key green to start) for OBS to key out - so the overlay is on the stream
  without covering the game on your own screen. The window holds the layout made for the
  screen, scaled to fit it, so a Window Capture stretched over the game lines it up; Settings
  says how much of the screen's pixels it shows it with, and Make it 100% sizes it to them.
  It opens where it was, at the size it had, and is edited in it as over the screen.

- **Audio Stream Haptics on a Steam Controller's trackpads.** A Trackpads row (off, low
  band, high band) makes the trackpads two more channels: each plays the chosen band, under
  or over the crossover, as a tone of its own at that band's pitch and its side's loudness,
  on top of what the grips play. A pad without trackpads ignores it.

### Changed

- **A Steam Controller's haptics reach 2000 Hz.** Its grips and trackpads were held to a
  DualSense's 80–500 Hz; they play 40–2000 Hz now, evenly by octave (the middle is 283 Hz).
  The grips' stream plays up to 1600 Hz, past which its samples make no tone; the
  trackpads' tones go to the top. The grips have pins of their own (Grip L/R: Amplitude and
  Frequency, and a second carrier) in place of the HD Rumble pins they shared with a
  DualSense and a Switch Pro; a saved patch's pins are renamed where they are, wires and
  all. A knob wired straight into a grip's or trackpad's frequency reads on the new scale,
  so away from the middle it plays a different pitch than it did. Trigger and trackpad
  click pitches in the Calibration window go from 40 to 2000 Hz on it (were 60–600).
- **A game's HD haptics and Audio Stream Haptics play the pitch they carry on every pad.**
  A pitch went over as a 0–1 that each pad read on its own scale, so a Switch Pro played a
  DualSense's 500 Hz at 1253 Hz, and a Steam Controller topped out at 500. Now each pad
  plays the pitch itself, as high as it goes: a Switch Pro to 1253 Hz, a Steam Controller
  to 2000, a DualSense held at its 500. A virtual DualSense with USB audio finds a game's
  haptic pitch from 40 to 2000 Hz (was 80–500), and no longer reads a tone an octave low.
- **Audio Stream Haptics' spectrum spans 40–2000 Hz** (was 40–1253 Hz), and its crossover
  goes to 1200 Hz (was 800). A saved EQ curve is moved so that each point keeps its pitch.
- **Network I/O carries the grips' pins**, after the others: a peer on 0.18.0 warns that
  its layout differs and leaves them out.

### Fixed

- **Audio Stream Haptics' rows line up at any text size.** Its labels and value boxes had
  fixed widths, so at a larger text size the labels ran into the sliders and a value like
  "270 Hz" ran out of its box over the slider. The label column is now as wide as the
  widest label (Capture from's switches in it too), every slider row has a value box of the
  same width on the same right edge, Balance and Rumble mix included, and every rail starts
  and ends with the others.
- **A Steam Controller's grips play a tone without a rattle under it.** Each grip's samples
  went out in a report of its own, and the pad played every tone over a buzzing rattle of
  its own; both grips now go out together in one report, as other tools send them, and the
  same tone comes out clean. The stream also keeps a steady pace (it swung its rate by an
  eighth to keep the pad's buffer filled; now it trims itself by at most 0.6%), glides to a
  new strength or pitch over ~3 ms instead of stepping to it every ~15 ms, and eases into
  full scale where two carriers add up past it instead of clipping.

## [0.18.0] - 2026-11-18

### Added

- **A layout grid on the canvas.** Modules snap to a grid of 28-point blocks as they're
  dragged (Alt drags freely), with their edges in the middle of a block and their size in
  whole blocks, so there's always a block's gap between two. A module dropped onto others, or
  grown into them, pushes them aside; so does one added from the menu, pasted (at the pointer)
  or inserted on a wire, which stays where it was put. The grid is drawn as faint crosses on
  the block corners (or lines, or dashed lines), with a brightness slider for low-contrast
  themes and, if wanted, a brighter line every 3, 5, 7 or 9 blocks (off to start with).
  Zoomed out past where the blocks crowd together it draws every second, fourth, eighth line
  at a floor of brightness - the lines a step drops fading out as it's taken - so a zoomed-out
  patch still says how big a module is. The I/O nodes Easy mode places around its sub-patch
  sit on the grid too.
- **Wires that go around modules.** By default a wire is a plain curve where its way is clear
  and takes the shortest way round any module in its way, with a berth you set; wires going
  round a module together go round it side by side. Or, along the grid: wires run along the
  grid's lines like traces on a circuit board, each in its own lane with clear space between
  where they share a gap, ordered so they cross as little as they can, eased into an S where
  pins nearly line up; a gap with more wires than fit widens, moving the modules beside it
  apart. Or plain curves straight over everything, as before. A dark edge shows which wire
  crosses over which.
- **A module's wires stand out.** Hovering or selecting a module thickens its wires a little
  and fades the rest of the patch part-way transparent (half at most, so everything can still
  be read), except the modules its wires lead to.
- **A wires menu** on the zoom toolbar, beside the grid menu: how wires are routed, how much a
  module's wires stand out (60% to start with; 0 turns it off), the range the activity glow is
  shown in (0 to 70% to start with), and what makes an Auto-Map bus glow: any reading, only
  readings moving from where they rest (a pad lying still goes dark), or only live input (a
  touchpad's position only while it's touched).
- **Wire opacity, in the wires menu,** from hidden to solid (40% to start with), with
  "Activity shows wires" (on to start with): a see-through wire shows more of itself the more
  its signal is doing. A hovered or selected module's wires show whole whatever the opacity,
  Highlight on or off.
- **Transitions, in the grid menu:** how long a module takes to glide to where it moved - a
  step along the grid as it's dragged, one pushed aside, an arrange, an undo - and its wires
  to their new routes, their ends on the pins all the way, and its frame to a new size - a
  step of the grid as its corner grip is dragged, a module grown by what it holds. Dragging
  the grip eases what the module holds along with its frame, the two together every frame -
  a module that keeps its shape (the Input Viewer) across and down alike, one axis after the
  other just as well - and dragged in past what it holds, the frame stops there, its bottom
  edge easing straight onto the grid line. 200 ms to start with; Off jumps as before. A
  module dragged freely follows the pointer at once.
- **Arrange, on the canvas toolbar beside the grid and wire menus, lays the whole patch out
  along its signal.** Modules go in columns by how far down the signal path they are - the
  patch's inputs (devices, a sub-patch's inlets) in the first, its outputs in the last, a knob
  or constant just before the module it turns - each column ordered so its wires cross as
  little as they can, and each module at the height its wires come in at, so a wire from one
  pin to the next runs level. Loops lay out like everything else; groups of modules not wired
  to each other stack one under another, and modules wired to nothing go in a row beneath.
  Sizes stay as they are, everything lands on the grid when modules snap to it, and one Undo
  puts the patch back.
- **A wire dropped onto an input that already has one asks what to do with the two:**
  Cancel, Replace the wire, or merge them through a module that combines them in a way that
  means something for what they carry - Add, Max, Min, Multiply or a Selector for numbers and
  sticks; Either (OR), Both (AND), One of them (XOR) or a Selector for buttons; an AutoMap
  Combiner or Selector for buses. The old wire goes into the module's first input and the new
  into its second (a Selector's two signal inputs, never its select), and the module goes
  beside the input, where nothing else is, so nothing has to be pushed aside. A wire moved
  onto a taken input leaves the one it came from once it lands. Before, an input quietly took
  a second wire the engine never read, and an Auto-Map port dropped its old wire. A new wire
  drawn out of a taken input and let go on empty space offers the same merges at the top of
  its menu - the module goes in beside the input with the wire there in its first input and
  its second left free for what comes next - and a module picked from the list below, whose
  output would land on the taken input, asks as a dropped wire does.
- **Modules with two big parts lay them out side by side when stretched wide enough,** a
  vertical bar between the two columns sharing the width out (double-click to reset); at
  their usual width they're one column, as before. The Area Mapper, Touch Zones and the
  Virtual Menu (in mapping mode): the settings and the field on the left, the mappings on
  the right as tall as them. 3DOF to 2D: the 3D preview on the left, the whole height of the
  module, the settings on the right - and wider still, Lean in a third column of its own.
  Controller 3D: the settings on the left, the 3D view on the right as tall as the module.
  Once they're wider than they're tall, Gyro to Stick Rotation puts its settings beside the
  circle and Audio Stream Haptics its scope beside the rows, as tall as the module.
- **The Input Viewer draws a Steam Controller as one.** It used to get the Xbox board. Now
  the Steam Deck's arrangement: the d-pad and face buttons outboard at the top with View and
  Menu up between them and the sticks, two sticks level either side of the Steam button, a
  square trackpad under each stick with its own finger and click, the aux button between
  the pads, and the back buttons low on the sides, L4 over L5 and R4 over R5, on a plate
  that lights while that grip is held. Touching a stick's cap lights its ring a little.
- **The Input Viewer scales with its corner grip,** every skin's board, keeping its shape -
  from half the size it was always drawn at, up. It was one fixed size.
- **3DOF to 2D has an Orient mode: the output follows where the pad's nose points.** It
  keeps a camera - a heading and a pitch - looking where the nose is: each tick the gyro's
  own turn of the pad is taken along the camera's up and its level right, so wherever the
  nose goes below the poles - rolled, pitched about its own tilted axes, turned - the
  camera ends up there, and twisting the pad about its nose does nothing (World and Player
  turn the camera with a twist of a raised nose). The pitch has no cap: over the top the
  vertical the camera turns about turns over with it, so the camera stays upright relative to
  the pad - its up is the pad's up, its right the pad's right - and a game that lets its
  camera loop, a spacecraft, loops with it: turned right about its own up the pad turns the
  camera right, pitched up about its own right it pitches it up, upside down or not, and the
  heading never turns round. A twist about the nose moves the camera nowhere, but it can
  turn the pad's up away from the camera's; once they are more than about 107° apart the
  camera turns over about its own look, so a pad rolled upside down and back level never
  leaves the camera upside down against it, mirroring the outputs. Which way is down comes
  from the orientation JoyShockMapper's motion library keeps, held to gravity, but gravity
  only holds the frame the turns are measured in: bringing it back after the gyro drifted
  never moves the pointer. Near straight up a nose moved sideways is a big change of
  heading; past 75° the camera takes it a little at a time instead of spinning on the spot,
  and gives back what it held back once it's below 75° again, a share of each move the nose
  makes (never while the pad is still): up past 75°, turned and back down, it comes down
  where the nose is rather than short of it. The camera matches the pad as far as the game lets it: at a 1:1 sensitivity with no
  acceleration curve, no ratchet and nothing else turning it - a game that stops its pitch at
  straight up parts from the pad over the top, until a Reset puts the camera back on the
  nose. The JSM module has it too, as FlexInput's own `GYRO_SPACE = ORIENT`. Auto re-center
  puts Orient's pointer back on the pad: once the pad has lain still for three seconds, the
  camera eases onto where its nose points and the heading back to forward, as a Reset would,
  sending no movement - whatever the pose's source. In Orient the preview's pointer is where
  the pad's nose is from the reference - the heading a Reset made zero, the pitch from level -
  and Edge turn goes by the same, so the edge comes where the pointer shows it. Orient's level
  is gravity's: a pad whose accelerometer was never calibrated (the gyro calibration, lying
  flat, zeroes its tilt) shows its pad tilted by what it misreads, and the pointer with it.
- **3DOF to 2D has a 3D preview of what it's doing.** The pad - its own icon, the one its
  device card shows; or that icon's outline; or its 3D model, half see-through at an opacity
  you set, picked in the preview's corner - sits in a sphere marked in degrees, seen from
  behind it the way it is held; drag to look round it, double-click to put the view back. A
  pointer runs from it to where the output lands: the arc along the heading ring from forward
  is the turn that becomes X, the arc up from there the tilt that becomes Y, and with roll let
  into X the pointer pivots along a yellow arc from where it would be without roll. An arc
  under the sphere is Lean, its ticks the threshold, and a legend says which mark is which.
  The pointer is where the module's X/Y outputs have added up to, summed by the module as it
  puts them out, and the pad is drawn as the output has it - its nose on the pointer, rolled
  as it is held - so pad and pointer agree in every mode; in Steering the pointer is the
  wheel's own angle. A neutral hold is a faint ghost the pad sits on at a Reset; the output
  leaves a trail for the last 0.6 s; past the Edge-turn zone a yellow sphere turns against the
  pointer as Edge turn keeps the camera turning, the zone ring with its blend as a fading band
  and Ramp's full speed as a dotted ring. Every pad is sized by its longer side, and one
  nothing names is drawn as the Xbox pad. The preview folds away like the other sections, a
  bar under it sets its height, and it can be pinned to a layout or an overlay on its own,
  with a style of its own in the layout inspector.
- **Panic mode resets 3DOF to 2D,** as it is engaged and as it is released: the
  Orientation output, Steering's wheel and the aim start over from neutral, as a Reset
  would, so what drifted or wound up while it was on is gone.
- **RWS Aim's flick stick has a circle that shows what the stick is doing.** The stick's
  travel is drawn with each part's job on it: the flick zone as an orange ring from the flick
  deadzone out, the forward wedge where a flick doesn't snap in green, Stick aim's disc inside
  the zone in blue (deeper where it turns faster), the dashed release floor a held flick follows
  the stick down to, and the ring round the centre where the speed gate starts timing a push.
  The stick is a live dot with a short trail, coloured by what it is doing - aiming, deciding,
  steering, flicked - and the speed gate's time runs out in a ring round it. While a flick is
  held, an arrow head outside the ring shows where it points, and an arc shows the turn it has
  made, dashed where the snap is still turning in. A slow push that shuts the flick zone greys
  it. A line under the circle says it in words ("flick? 40 of 120 ms", "flick +120°", "steering
  · zone shut"). The settings sit beside the circle, or under it in a narrow module, in groups
  named and coloured after the part of it they set - the flick zone and forward wedge, the snap
  and tracking, Stick aim, the speed gate - with where the flick goes and the stick block
  below. The deadzone is called the flick zone and the smoothing the snap time, which is what
  they set, and "slow = aim" is the flick speed gate, ahead of its time: on, only a push that
  reaches the flick zone in time flicks (switching it on with no time gives it 120 ms). The
  circle and each group pin on their own, and the pinned circle carries every flick setting
  for the gamepad; flick rows pinned before keep drawing as they did.
- **Trackpads read as sticks, and RWS Aim flicks from them or the D-pad.** Each touch field
  has a Vec2 on the AutoMap bus and on the pads that have one - Touch 1 XY and Touch 2 XY (a
  Steam Controller's Pad L XY and Pad R XY, a DualSense's two fingers): where the touch is,
  ±1 from the middle with up positive, after the pad's trackpad calibration, and the middle
  while nothing touches, so a pad can drive what a stick does. They sit with the other Vec2s,
  after the D-pad, on a pad's node and in the lists; a saved pad node gains them there too,
  its later pins' wires moving with their pins. Wired into RWS Aim's Flick input, a trackpad
  or the D-pad flicks as a stick does, and the stick block covers it - a trackpad's whole
  touch field, so its touches don't reach its own mappings; before, only the two sticks
  could be blocked.
- **"Block stick: In flick zone" lets the stick through while a slow push has the zone shut.**
  With the flick speed gate on, a push too slow to flick isn't flicking, so the stick is left
  to what else it is mapped to, even out past the flick zone.
- **RWS Aim is calibrated over the game, from a widget on the config overlay.** The module's
  body no longer carries the calibration method and output controls: its button pins a Real
  World Calibration widget to the config overlay of the tab in front, or says it is already
  there. Each RWS Aim has its own button and widget, labelled with the pad that drives its
  Rotation input. The widget is one big button and needs gamepad navigation on; pressing it
  puts large prompts in a click-through window over the game. First choose what to calibrate:
  South Mouse Scale, West Stick °/s, North Gyro scale, East cancels - while you choose, the
  pad's aim reaches the game (only the four face buttons are held back), and the prompt asks
  you to aim straight ahead, level with the horizon. Then turn one full 360° in game: the
  flick stick for the bulk of it, the controller to line up exactly with where you started.
  The snapshot of the starting view is always on, and a ring with a travelling arrow shows
  the angle measured so far. South finishes, East cancels, and the result (old value → new,
  or why nothing changed) stays up for four seconds. The choice sits at the bottom of the
  screen and the turn at the top, so the middle stays clear.
- **RWS Aim scales a pad's own gyro, for games that aim with it.** It has a Device input
  and a Map output, both AutoMap: wire the pad in and the Map output on to the virtual pad,
  and the bus passes through with its gyro axes multiplied by the new `gyro` value - the
  calibrated scale - times Real World Scale, pitch by the gyro V/H too. Calibrating Gyro sets
  `gyro` so the game turns as far as the pad does. A patch saved before gets both pins after
  the ones it has, so its wires stay; the value can be pinned and is saved in `.fxrws`
  presets.
- **Overlays can show on any monitor.** With more than one connected, a picker beside the
  overlay buttons in the header - a monitor with the display's number on it - chooses the
  monitor every overlay covers - the info and config overlays, menus, the calibration
  prompts - and so the one a calibration's screenshot is taken of. Each overlay places itself
  there in that monitor's own pixels, whatever its scale, and edits there: where the cursor
  is over an overlay is measured from the overlay, not the desktop's corner. They sat at the
  desktop's corner, on the primary monitor, sized from whichever monitor the main window was
  on. The choice is kept; a monitor that has been unplugged falls back to the primary.
- **Theme and control font settings** in Settings → Display: the accent colour (what is
  selected, lit or on, egui's blue until changed), a tint the greys lean toward with its
  strength (0% = plain grey, lightness kept), and the font - normal or console, regular or
  bold, 11 to 18 points (Normal Regular 15 by default; the size applies when the slider is
  let go). The controls - every button, dropdown, value pill, segment and switch - take it at
  its size, and so do a module's own words beside them, on the canvas and pinned: section
  titles, a row's caption, the words beside a value, a module's notes (they were egui's small
  9 points beside the pills' 15). Labels inside graphs and pictures - a curve's axis marks, a
  scope's scale, the 3DOF preview's degrees and legend, a knob's reading - keep their own
  sizes, which a pin of a module with a graph scales in the Inspector (Text → graph labels,
  60% to 200%); other labels, hints,
  headings, Easy mode's cards, the mapping cards, the calibration
  panels and the overlays take its face and weight at their own sizes scaled by it (unchanged
  at the default 15); monospace text and the canvas's pin labels, which are sized to the
  layout grid, keep theirs. Console and bold are drawn as wide as normal text at that size,
  so a setting fits the same room whichever face it is, and a larger size widens the rows
  (they wrap to another band) instead of spilling out of the pills. A pin can cap its text in
  the Inspector (Text → cap size, at most 11 to 18 points): a larger setting then leaves it
  as it is at the cap, its rows where they were laid out. Text a control can't hold
  is drawn smaller to fit before anything is cut short. Bold uses the system's bold face
  (Segoe UI / Consolas on Windows, DejaVu on Linux). The tint reaches the greys painted by
  hand too - node borders, graph backdrops, hint text, the calibration panels, Easy mode's
  side panel and device cards, the mapping cards - and the text greys. The grey tint and the
  font are on the gamepad settings panel as well.
- **A redesigned pinned row can wear either look.** Style 1 is the look it had before the
  redesign, Style 2 the module's own - value pills, joined segments. A layout saved before
  keeps Style 1, a new pin is made as Style 2, and the layout editor's inspector switches
  between them. Every redesigned row has it: the Response Curve family's scale, range, grid
  and Two-way rows, the Oscilloscope's and Trigger Scope's controls and grid rows, RWS Aim's
  view, flick and calibration rows, the Area Mapper's options, layers, press mode and border,
  the Virtual Menu's options, Vec Reshaper's rows, 3DOF to 2D's mode, hold, roll mix,
  steering, Edge turn, orientation and inversion rows, Stick Rotation's six rows, the
  Envelope's, the Oscillator's, and the small modules' (Average, Delay, DC Filter, Counter,
  Logic Delay, Sample & Hold, Has Changed, Inverse, Quantize, Vec to Deflection). JSM Config
  has one look. A Style 2 row is one band at the largest size its frame holds both ways, its
  pills sharing the frame's whole width, centred in a frame taller than that, and never draws
  outside it; a pin of several bands shares its frame's height among them. The rows that were
  bare drag fields and checkboxes are drawn from the gamepad's own field list, so the pills
  are the fields the pad walks, in its order. Each control's tooltip is the module's own
  description of that setting, and labels are names - Crossover, Peak hold, Takes over above,
  Exclude Y, Lean threshold, Edge zone, Real world scale. 3DOF to 2D's Pointer and Steering
  rows wear the modes' drawings as the module does, and a row of one band held to its scale
  by a narrow frame fills the frame's height (up to three times its own).
- **NAND, NOR and XNOR are modules now.** The three gated pairs the AND / OR / XOR set
  was missing: two Bool inputs, one Bool out, each its sibling with the output negated —
  the same relationship the gate glyphs already drew with a bubble. They come out of the
  palette like the other gates, wearing their glyph.
- **A Constant can be read to a resolution.** Under the number sits one divided pill:
  `res` on the left, the digits it keeps after the dot on the right — `int`, then `1`, `2`,
  `3`, `4` — and the value cell is dragged across its width to set it. The resolution is also
  how far a drag of the number moves it: a box reading tenths moves in tenths. The value snaps
  to it, in the box and in the engine alike, so `3.7` read at whole numbers drives `4`
  downstream — while the number itself is left alone in storage, so stepping away and back
  gives `3.7` again.
- **A Dropdown menu can be walked from outside it.** It takes an optional `shift` input now:
  whatever that pin says is added to the option chosen on the module - not replaced by it - and
  wraps in both directions, so a dial, a stepping switch or a comparator moves through the menu
  from wherever it was left. The module marks the option that is actually coming out rather than
  the one it was set to - the `shift` inlet and that option are drawn green - and choosing an
  option while the pin is holding it somewhere else moves the base, so the option you click is
  the option you get. A menu saved before gains the pin the first time it draws.
- **A module's header says what the module is.** Hovering its name, or the symbol it wears
  instead of a name, shows the name the patch calls it by - for a renamed module, yours and
  then the module's own - and, under a rule, what the module does, in the words of
  `docs/MODULES_REFERENCE.md`'s Purpose lines, 75 of them, plus the six modules the
  reference leaves unsaid.
- **The Virtual Keyboard & Mouse can Choose its keys** as well as learn them: Choose… opens
  the picker on its keyboard and mouse alone, and every key picked becomes an input, named
  as Learn names it (a key it has already, by either name, isn't added twice). Learn,
  Choose… and Clear unused are the house buttons, a column of one width beside the inputs.
- **Mapping cards scroll in a window of their own in every module that has them,** as a
  Remapper's do: Touch Zones', the Virtual Menu's and the Area Mapper's card lists, and each
  of 3DOF to 2D's two Lean lists. The part above the cards - the zone or cell tabs, the
  status, Learn / Choose / Add - stays put; the cards scroll under it, in the height the bar
  under the window gives them (the frame growing or shrinking by as much), never less than
  that top part and one card; double-click the bar and the window is as tall as its cards
  again, which it is until the bar is first dragged. They were drawn straight into the
  body, every card making the module taller - and 3DOF's two Lean lists shared one scroll,
  where Lean Left's cards pushed Lean Right out of view and the scroll misbehaved. A card
  list pinned whole keeps the same minimum: the layout won't size it below its top part and
  one card.
- **A pinned Envelope graph can be drawn differently from the module it came from.** The overlay
  inspector's graph row - the one that already carries a copy's colours - now also offers
  `grid`, `labels` and `snap`, each with `module` (follow the module on the canvas), `on` and
  `off`. `module` is the default, so every copy saved until now looks exactly as it did. A
  pinned Response Curve graph can set its grid and labels the same way.
- **Gradient fills in layouts.** A rectangle's or ellipse's fill, and an SVG's tint, can be a
  linear or a radial gradient instead of one colour - in Easy layouts, sub-patch layouts and
  overlays. Selected, the object shows its gradient's line: drag its two ends (a radial one's
  centre and edge), the diamond where the middle of the colours falls, and the colours along
  it; double-click the line for another colour there, right-click one to take it off. The
  inspector lists the colours with where each sits, adds one in the widest gap, and sets the
  bias. The handles are on top of everything while their object is selected, so another
  object over it doesn't take them, and Shift or Ctrl catches a dragged one on edges or
  centres as it does a moved object. A colour that's see-through fades the gradient out
  rather than darkening it, and a radial gradient stays round in a box that isn't square.
- **Moving a layout object catches on the others:** with Shift held its edges snap to theirs,
  with Ctrl its centre to theirs, within a few points, with a guide along the line it caught
  on. Alt resizes about the centre, Shift with it keeping the shape, and Ctrl catches a
  resize's moving edges on the others' edges or centres, whichever is nearer. A modifier held
  while a layout is edited says what it does there, in a panel at the window's bottom left,
  as the canvas does for its own.
- **Layout tabs.** An Easy layout, a sub-patch layout and an overlay can have tabs, one
  showing at a time. Each object is on one tab, or on all of them (the Inspector's `tab`).
  With two or more, they're a row across the layout's top and the layout sits beneath it -
  in Easy mode under the header, staying put as the layout scrolls; on an overlay across the
  top of the screen. A click on a tab shows it, and the pad's LB / RB step along them.
  Editing, a double click renames a tab, the tab showing has a × that takes it off - what
  was on it goes to the tab before - and a + at the row's end adds one. The layout editor's
  `tab` picker shows another tab or adds one; the first added makes two, with what was there
  on the first.
- **A whole module as a widget.** Picking what to pin, every module on the canvas has a
  glowing ring round its fold chevron, and under the pointer the whole module glows: it pins
  the module whole, as a widget of its own size, laid out as
  the module is at that size - a curve's graph shrinks to leave its rows room - starting at
  the size the module has on the canvas. Remapper, Map Action, Combiner and the Network
  modules keep the card views they had. With the pad, on the Easy body and the config overlay
  alike, there's nothing to go into: the walk goes straight on through the widget, each field
  of its rows a stop of its own and its graph another, ringed as a widget pinned on its own
  is. South edits the field - or flips a switch there and then - and goes into the graph's
  dots; an editor that keeps the pad to itself once entered (JSM's) is entered as before. A
  section's heading is a stop too, and South folds or unfolds it, so the settings of a folded
  section (3DOF to 2D's Orientation output and Invert Axes start folded) are in reach; a row
  whose settings are all greyed out is passed by. The Inspector's `zoom` lays the module out as if the widget were
  bigger and draws it smaller to fit (or the other way), from 40% to 200%: zoomed out, its
  buttons and values come out smaller and a graph takes the room they leave. The Inspector
  also picks which of the module's sections the widget shows - 3DOF to 2D's Lean, say,
  left out - and can keep them all open, with no heading to fold them by. Its graph colours
  reach the module's graphs, and a JSM Config pin has a colour for its words too (the tuning
  faders' names and values, the curve's labels). JSM's faders are stops of their own here, so
  its editor is the text alone - LB / RB don't switch it to a second copy of the faders - and
  Select on a fader whose setting takes a pair splits or joins it, walked onto or entered.

### Changed

- **The widget you're working in keeps its buttons from your shortcuts.** A gamepad shortcut
  you assigned whose chord needs a button the widget being edited acts on - its D-pad, face
  buttons and triggers, a card list's or Touch Zones' bumpers, Select where it splits a JSM
  setting's pair - waits until you back out of the widget, instead of firing alongside it or
  taking the button from it (Home held round the D-pad left the widget without its D-pad).
  So does one whose chord a list open over the pad uses (the Choose picker, the presets, the
  gamepad settings), and the layout's tab buttons wherever the widget selected uses them.
  Between widgets, the Home + D-pad shortcuts work as before, and a second pad's always do.
- **Settings is laid out as a form.** Every setting's name sits in a column as wide as the
  longest name, and its controls start at one edge beside it - checkboxes too, named by the column (On launch,
  Physical mouse, Disconnects) - with its note under the controls at a readable size, the
  same gap after each and the same width for every slider, value box and dropdown. Names
  had a colon or not, controls started wherever their name ended, notes came in two greys at
  egui's smallest size, and the keyboard hotkeys, folder paths and buttons were each drawn
  their own way. Performance's groups have subheadings (Input and output, Processing,
  Window, Where the time goes).
- **A MIDI message is chosen in Choose's MIDI tab.** Beside Keyboard & Mouse, Gamepad and
  Macros, it builds the message from its type, channel and number - the D-pad's Up / Down
  walk them and Left / Right change them - and adds it to the side being chosen, as an
  input on any channel or an output on one, South from any row. It replaces the MIDI…
  button and its window on the Remapper, a Lean section and Touch Zones, Virtual Menu and
  Area Mapper zones, which crowded their action rows. A card's MIDI chip still opens the
  window to tune it, and so does JSM's MIDI… command.
- **Learning a MIDI output hears every MIDI In,** as learning an input does. The dropdown
  that asked which one, shown while learning, pushed the action row past the card - with
  no MIDI In to choose from as well.
- **Layout editing in Easy mode is a mode of the window, not a strip under the bar.** 🎨 and
  🔧 sit at the right end of the header row. Editing, the preset bar and its Save and Load
  give way to the layout editor's tools in the same row, and the Devices panel becomes the
  Inspector: what the selected object is, where it sits and how big it is, and its options,
  in sections under headings in the modules' own style - value pills, colour pills, joined
  choices - every row ending on the same edge. The options were a strip of egui's small
  controls under the preset bar that pushed the whole layout down while editing. Save and
  Load are drawings, where they were 💾 and 📂, and 🔧 brings up the sub-patch editor if it
  is open already, minimized or not. However narrow the window or large the UI scale, the
  preset bar narrows - and its label goes - before anything in the row reaches the buttons
  beside it; it never went under 220 points, so at a large UI scale it ran into them.
- **The layout editor's tools are the canvas's,** in Easy mode, overlays and sub-patch
  layouts: the magnet for snap, the grid as a value pill, and drawings for the text,
  rectangle, ellipse, line and picture to add, where there were emoji and words. An
  overlay's and a sub-patch node's inspector is one slim strip in the same style, each
  control as wide as its words, its sections in a line that wraps only where its room runs
  out, where it was egui's small controls.
- **A layout being edited looks as it will.** Its objects are drawn whole, and the ones under
  the pointer ease see-through so whatever they cover shows; pinned modules were greyed out the
  whole time. An object's outline shows only while the pointer is over it - the selection's
  always - where every object had a blue frame. The same in sub-patch layouts and overlays.
  The snap grid shows only while an object is moved or resized, or the pointer is on the
  grid's pill, and so do an overlay's anchor zones; they were there the whole time. Where an
  overlay's inspector would run across most of the screen - a 3D viewer's has a dozen
  colours - its sections become tabs; and a chevron at its start folds it away to the
  object's name, so the object can be moved without it in the way. An overlay's anchors -
  an element's anchor point, and the line to the element it's anchored to - show for the
  selection only, where every element's were always there; the anchor switch on the
  toolbar shows them all.
- **The pad's LB / RB step the layout's tabs, and Home + LB / RB the patch tabs.** LB / RB
  keep to the patch you're in: in a layout with no tabs they do nothing, and the legend
  doesn't offer them (they used to step the patch tabs). All four are set in Settings -
  the patch tabs' as gamepad shortcuts with the others, the layout's as buttons of their own
  - and in the gamepad's settings panel.
- **An Easy layout taller than its panel shades the edges it's cut off at:** a thin shadow
  along the top while it's scrolled down, along the bottom while there's more below, so
  content cut off at the frame reads as scrolling.
- **The mouse has the layout back from the pad as soon as it's used.** With gamepad
  navigation on, the pad's selection kept its glow and the Easy body kept scrolling back to
  it, so every turn of the wheel was undone. Clicking, scrolling or touching - or moving the
  mouse, once the pad has been left alone a moment - now fades the pad's highlights, hides
  its cursor and stops the following, until the pad picks or moves something again. On the
  config overlay a click or a scroll does it (over a game the cursor moves by itself), and
  what the mouse is over becomes the pin that passes its input through.
- **A curve edited on the config overlay with the right stick keeps its cursor.** Where the
  left stick passes through to the game to be felt, the right stick edits instead - and it
  left no cursor to add, delete or grab a dot with. Picking a dot, the right stick now leads
  the cursor over the graph and the D-pad steps from dot to dot; a grabbed dot moves with
  the right stick, and the cursor comes back on it once it's let go.

- **Module bodies follow one style,** written down in `docs/MODULE_UI_GUIDELINES.md`.
  Settings are value pills - drag across, or double-click (or Ctrl-click) to type, in the
  units shown (74 into a zoom of "74%"); double-click the word before the value to put it
  back to its default - joined
  segments and switches, in bands that wrap to the module's width, where they were egui's
  checkboxes, bare number fields, sliders and dropdowns of every size. A two-value setting is
  the Switch module's button; a short list is a divided pill - label on the left, current
  value on the right - scrubbed by a drag across the value. Every on/off switch - the house
  button, the word toggles, the paired switches in a header, the Switch module, JSM's `tune` -
  is outlined in both states, in the selection's colour while on, so a switch reads apart from
  a button, a one-of-several selector or a value pill. A pill shows its whole name when there
  is room for it and its value (`stabilise`, `forward deadzone`, `recenter`, `roll mix`,
  `flick output`) and the short one when there isn't; nothing is sized for the long name.
- **A value box being dragged shows where its value is.** A dark field with a darker shade of
  the accent filling it from the start of the range to the value - from the middle for a
  range either side of zero. A range across orders of magnitude (a time up to a minute, a
  frequency up to 200 Hz) is measured on a log scale, so 100 ms of a minute is plainly there;
  a value whose range is a million wide or more (a Constant, a Counter's limits) fills the
  whole box in that shade. The same for every number box egui draws, in modules and windows
  alike.
- **Buttons in module bodies wear the house style:** MIDI Out's Unmute and the MIDI picker's
  Add, the 3D viewer's colour Reset / Save… / Load…, Network Receive's Copy, and a raw
  pad's Learn, Clear unused and motion setup (Skip, Cancel, Use it, Redo, Try again) are
  action-row buttons in the controls' font, where they were egui's small grey ones. The
  Remapper's preset Save and Load are drawings on square buttons, like every module's Save
  and Load, where they were 💾 and 📂.
- **A module's name never decides how wide it is, and never runs under the buttons beside
  it.** It's painted in the header's room: whole if it fits before the controls at the right
  edge, cut with dots if only part of it does, and left out if the room is smaller than a word
  worth reading - it is always in the hover text, and widening the frame brings it back. Laid
  out like a control, the name added its own width to the module: "DC Filter" needed a
  168-point module for two numbers where the same module called "Average" managed with 140, a
  Selector's name ended under its `+`, and a Response Curve's sat under Save / Load / Reset.
- **Pin labels are short on the canvas and full on hover.** `out_0` and `in_11` come down
  to their number, the common words have fixed short forms (`dir`, `lat`, `sel`, `chg`,
  `inc`, `dec`, `def`, `ang`…), and anything else longer than four letters loses its tail —
  with the real name in the hover text. Only modules small enough for a block to matter do
  this; a Remapper keeps its labels spelled out, and the names stored in a patch are
  untouched. Curve pins read `i1 o1`, `i2 o2`; Map Range's four range pins `in↓ in↑ out↓
  out↑`. Hovering any pin label shows the pin's full name and the module and pin at the other
  end of each wire on it. AutoMap pins carry no label, except on the device modules, where
  the pin is the device.
- **The small operations wear their symbol, and carry their `+`/`−` in the header.**
  Add, Subtract, Multiply, Divide and Min/Max show `+ − × ÷ ↕` where their name was —
  the name moves to the hover text, and a module the user renamed keeps its name — and
  the row of buttons they used to carry under the header is gone: the pair sits at the
  header's right edge, and the module is its header and its pins and nothing in
  between. Every one of them, gates included, stays 112 points square; five inputs fit,
  a sixth takes another block and hands it back when it goes. Greater / Less Than show `>`
  and `<` (`≥` and `≤` while or-equal is on), and their "Equal — counts too" row is a single
  `or equal` button in the Switch module's style.
- **The same modules are drawn with a glyph.** The gates' — AND, NAND, NOR, NOT, OR, XNOR,
  XOR — are the drawings now kept in `app/assets/modules/`; the arithmetic (`+ − × ÷ ↕`) and
  the comparisons (`> < ≥ ≤ = ≠`) are cut to the same idiom: a 59×59 box, a 4-point stroke
  with round tips, no fill. Each is painted into whatever band the module's pin rows leave,
  centred on the module, up to one block wide, and not at all once the band is too small to
  read - painted, never allocated, so a glyph can't grow a module or take a row from its
  pins. The comparison glyph follows or-equal like the header mark does. Clamp shows the
  transfer it performs — flat, ramp, flat — Map Range a diagonal between two corner brackets,
  Axis to Vec two leads merging into one, Vec to Axis one splitting into two, Quantize a
  staircase, and Vec to Deflection a vector bent away from straight ahead with the arc that
  says by how much. Abs and NOT are square now, keeping a band for `|x|` and the inverter.
- **Constant is one number box that sizes itself to the number.** No grip and no width
  setting: the box is as wide as the digits it holds - measured against the text as
  displayed, trailing zeros trimmed - with a floor that keeps `9999.99` inside 112 points,
  while `10000.00` takes the frame a block wider and hands the block back when the value
  shrinks. The box sits centred under the header. Folded, it shows its number in the band
  under its header, as a folded Knob and Readout do.
- **Switch, Inverse, Logic Delay, Has Changed and Vec to Deflection came down to 112 points
  square.** In every case the extra width was a label rather than a control: rows that spelled
  out "Delay", "Time", "Hysteresis" or "Angle" beside their values, or a name in the header
  wider than the pins underneath. Inverse has a small sign/range button and a max pill; Logic
  Delay is three rows; Has Changed has its hysteresis pill between the pin labels; Vec to
  Deflection is `∠` with one pill for the angle unit; Switch's button is painted across the
  bottom of the frame instead of widening the column between its pins.
- **Quantize is 112 points square,** its body two pills under the pin rows where it was a
  Factor drag box and a Rounding choice with four words spelled out: a `÷` pill (the number
  counts subdivisions per unit) dragged through doublings (1, 2, 4 … 1k), and the rounding
  word, which opens a short list when clicked. A factor coming down a wire shows on the pill,
  which then stops pretending to control it.
- **Sample and Hold shows its numbers.** The body carries two readings: what the wire is
  bringing in, in the header's strong colour, and what the module is handing out — dim while
  the trigger or gate is idle, amber while it's doing something, so *holding* and *following*
  look different. Its mode, Sample or Hold, is one button labelled with the mode it is in, and
  clicking it renames the second pin between `Trig` and `Gate` as before; the header wears an
  `S/H` mark. It's 112 points square, and a nine-figure value doesn't change that.
- **The Readout reads.** Its number is centred on the module and fills whatever box it's
  given - the type steps down from 34 points to ten until it fits, and a number too large for
  four meaningful decimals is written in scientific notation - while the box is a constant
  rather than whatever the reading happens to need, so the module never jumps as a value's
  digits come and go. It starts 84 points across, and its corner grip takes it in both
  directions, down to one block across by two down - enough for a row of readings along a
  patch. It reads in the units of what it is wired to (a motion sensor's °/s or G, a Feedback
  Control outlet's %). Folded, it shows its number under its header.
- **The Knob fills whatever frame its corner grip gives it.** The face was a fixed 56-point
  dial in a module that could not be resized: dragged wide it becomes a horizontal fader,
  dragged tall a vertical one, and a fader is thin by design, so the grip can take a knob to
  one block in either direction; it starts 112 points square. A dial keeps its reading in its
  middle, its indicator stopping short of it; a fader with height to spare writes the number
  under its track, and a strip a block tall at the end of it. The Uni/Bi range switch is in
  the header and the output label is gone. Collapsed, a knob draws no face and shows just its
  number in the band under its header - collapsing one is how you keep it from being nudged.
- **A Text note takes its size from the module's corner, not from a grip floating at the
  bottom of the writing.** The module's corner grip drags both ways, in blocks, and the text
  field covers the body it's given - no inner border, no padding that shifts with how much is
  written: the width is what the text wraps to, the height is a floor the text overruns by
  growing the note another whole block, and back down to the floor when the lines go away.
  Its settings — font size and colour — moved to the right edge of the header, so the body
  is nothing but the text. A note saved before keeps the width it had set for itself.
- **The Dropdown menu is a column of its options under its reading.** It sized itself from a
  `box_width` parameter that could be dialled up to 600 points, wrapped its reading in a resize
  frame, led every row with its own `×`, and drew its handle as a monospace `≡`. Now the current
  option is the reading on top, then a row per option - handle, the option's text cut at the
  column's edge with the whole of it on hover, the `×` at the right edge - and the `+` that
  adds one at the right of the header. The corner grip widens it, so long option names can be
  read; its height is its rows'. A patch that had set `box_width` keeps the parameter, which no
  longer moves anything. The list it drops down asks for the height its options need: it was
  egui's default of about four rows, so a menu of eight made you scroll.
- **The Counter's settings are cells, not a column of labelled rows.** It was a mode strip, an
  "Output" row, a "Step" row and a "Range" row with two captioned boxes, 336 points across,
  most of that the words beside the things they named. The cells are the module now - the mode
  two per row so the words stay whole, the output pair, the range and the step as pills with
  the reset at the end of the step row - and it is 196 by 168, with no corner grip. Its six pin
  words are drawn short on the canvas (`inc`, `dec`, `rst`, `step`, `min`, `max`).
- **Delay, Average and DC Filter are pills.** Each one was a label, a slider rail and a value
  box per setting, with a "Channels" row across the body on top: 252 points of module to hold
  one or two numbers. The settings are pills you drag across or double-click to type into,
  each with its word written above it - Window, Spikes, Decay - and a channel - always an In and
  its matching Out - is added from the header's `− +` the way the variadic operations add a
  pin. Delay wears a stopwatch in its header and the word "Delay" over its number. Delay is
  112 by 112; Average and DC Filter 140 by 112.
- **The Oscillator is a shape, a wave and two numbers.** It was three rows of small controls -
  four shape buttons, a unit toggle and a DragValue, a "Phase" label with a DragValue and a
  Bi/Uni pair split by a separator - and then a waveform stretched across whatever width that
  left. The shape is one strip of four cells, the wave a painted band between the shape and the
  numbers, and the frequency and the phase are pills, each with the toggle that says how to
  read it beside it - hertz or the period in milliseconds, -1..1 or 0..1. A pill whose pin is
  wired takes no drags: the wire's value is what the module shows. 196 by 140.
- **The Switch makes room for the label you give it.** The button was a fixed 64 points with
  the caption shrunk to fit inside them — a two-word label came out at eight points. It is now
  measured from the caption at the size it's painted at, with the icon taking a square beside
  it or above it wherever it was put: a long caption takes another block and hands it back.
- **Selector and Split are columns of port strips.** A strip per port, each carrying the
  port's name — the field edits the pin's own name, which is what the patch stores — a handle
  that drags the port up or down the list, taking its wire with it because the engine reads
  these by position, and a `×` once there are more than two to choose between; `+` is in the
  header. A strip is on the row of its own socket, and a numbered port draws no label beside
  the socket, so adding a port moves the module by one row on both sides; the strips are one
  width and end at the edge their sockets are on. The interpolate setting sits on the row of
  its own pin, above the strips. The port the selection is pointing at wears a glowing edge;
  interpolating splits the glow between the two ports the value sits between, so the light
  slides along the list. A name too long for its strip is cut with dots, whole on hover.
- **A Macro Output's ports are a strip column, like a Split's.** Each row used to measure
  itself out as an icon button, a 96-point name field, a 58-point dropdown, a `✕`, and a
  button named "+ Add output" underneath: 308 points of module to name a pin. Now each row is
  handle, icon, name, the type (Bool, Float, Vec2, Any) and the `×` at the right edge, on the
  pitch its sockets are laid out at so a port's socket is level with the row that names it,
  with the `+` in the header. The name beside the socket is gone (it was the same word twice),
  and the rows are as wide as the names on them, so a port called "Right Trigger, half
  pressed" takes the width it costs to read it. The name is painted, cut with dots at its
  cell's edge; a click opens it for editing.
- **Every list of ports moves the same way.** A Selector's, Split's, Macro Output's,
  Dropdown's or AutoMap Combiner's, Fork's or Selector's row is dragged by its handle or its
  name: it rides under the finger, the rows it passes slide aside, and the move lands as one
  move, wires and all, when the finger leaves; a drag is never also a click. The Combiner used
  to stand still and draw a line where the row would land, and the Dropdown's and Macro's
  rows could only be picked up by the dots at their end.
- **A port's name opens for editing with its text in it,** selected: type to replace it, or
  click / arrow into it. On a Macro Output, Selector or Split, renaming opened an empty field,
  so changing one letter meant typing the name again. The module widens as a long name is
  typed (up to ten blocks).
- **AutoMap Splitter and Collector list their ports as strips, on their sockets,** as Split
  and Selector do: each port's strip is on the row of its own socket, from the top of the
  body (the bus pin is on the header), with `add pin` under the last one, and the sockets
  carry no small name of their own beside them. A strip shows the pin as a mapping card
  does - its button glyph, in the pad's own family, then its name in the controls' font and
  the strong text colour - or the name alone for a pin with no glyph. Every pin with a drawing
  anywhere wears it: a stick's or the D-pad's axis, the pad's gyro and accelerometer axes, the
  cursor's move as well as its delta. Port names are never shortened - which port feeds what
  is what these modules are read for - so a long learned name makes the module wide instead.
  `add pin` is a pill the strips' full width whose list shows each pin with its glyph, and
  MIDI…, Learn (the Collector's) and Clear are one action row in the Remapper's button style,
  Clear greyed while every port is wired; the MIDI picker opens under the row. The list ran
  down the body at its own pitch, in small grey text, each row led by its `×`, under sockets
  that each said their name again, and its buttons were egui's small ones. An Inlet or Outlet
  sets its type from a `type` pill.
- **AutoMap Fork and AutoMap Selector list their ports as strips,** like Split and Selector:
  a row level with each socket, a handle to reorder, `×` on the row, `+` in the header. They
  were a stack of labels over a "+ output" / "+ input" button.
- **The AutoMap Combiner's port rows are one strip wide,** a block per port, each row as wide
  as the longest name and device label in the list - with different devices attached the rows
  came out at different widths - and its rule and port dropdowns lined up with the strips'
  right edge on every row. Its `+ input` moved to the header, and the list of ports offering a
  pin moved from the end of the row to its hover text. The Motion "Section" dropdown is as wide
  as the two dropdowns on the pin rows under it, and in Correlate mode the noise gate has a row
  of its own.
- **MIDI In and MIDI Out list their messages the same way:** a strip each on its own
  socket's row - a handle that moves it, its name, its `×` - with no second name beside the
  socket, then the picker that adds one and an action row under them (Learn and Clear unused
  on a MIDI In, Clear unused on a MIDI Out). They were small rows of `×` and name under
  sockets that named themselves again, with Learn, Clear unused and the picker up in the
  header. MIDI Out's Thru is a switch in the same style, where it was a checkbox. The
  picker is pills too - the type, the channel, the number (a note with its name) - laid out
  for the width there is: one row when they fit, else the type and its channel over the
  number and Add. It was egui dropdowns and a bare drag field wrapped into ragged lines.
- **AutoMap Fork has `select` as its first input,** as on Split and Selector; it was the second.
  Patches saved before are converted when they load: the two pins change places and each keeps
  its wires.
- **An AutoMap socket with no label sits on the header row,** where it is when the module is
  folded, on modules with one bus pin on that side - so folding doesn't move it, and the bus
  in and out line up. Strip modules keep a socket by each numbered port. A device module's
  header is a whole number of blocks tall, with its rows centred in it.
- **The AutoMap lists show the bus grouped by kind:** the sticks as Vec2s, the axes, the
  buttons, touch, motion, then the keyboard and mouse. Pins the bus gained over time sat at
  its tail, after the mouse - a Steam Controller's pad clicks and grips, the trackpads'
  press - and now sit with their kind in the AutoMap curve's pick, the Splitter's and
  Collector's `add pin` and the bus readout. The bus itself keeps its order, which network
  peers read by position.
- **A module has one resize grip.** The second grip inside Oscilloscope, Trigger Scope,
  Vectorscope, the Response Curve family (and the AutoMap curves), Vec Reshaper, Controller 3D,
  Audio Stream Haptics, JSM Config, Touch Zones, Virtual Menu, Area Mapper and the Envelope is
  gone: the module's own corner grip sizes the graph, scope, pad or editor, which takes whatever
  the frame leaves after the rows of settings. The size is saved in the patch with the module.
  Sizes set with the old inner grips are not carried over, so these modules open at a default
  size. Vectorscope and the Area Mapper field stay square, in the middle of the room they have,
  the Vectorscope with no padding round it; Touch Zones in split mode shares the width between
  its two pads; Vec Reshaper stacks its curve and its preview pad, with a bar between them
  that shares the height.
- **The SVG module is sized by its corner grip** like every other picture on the canvas, the
  drawing kept to its own shape inside, and drawn at the pixels it covers - the screen's
  density and the canvas's zoom - so it stays sharp zoomed in. Load and Clear are drawings
  in the header and the tint a swatch their height, in one row at the header's right edge.
  With nothing loaded it says so in the controls' font. It was a fixed 160-point square, its
  name laid out beside egui's small buttons and holding the module as wide as the two.
- **Remapper and Map Action can be resized with the corner grip.** The width sets the scale
  of the mapping cards. The height is a window onto the list, which is cropped and scrolls
  with the wheel, touch or gamepad like a pinned Remapper widget. Their Learn, Choose and Add
  buttons are bigger, a size a finger or a pad's highlight can find, sharing the row's width.
- **Pinned whole, a Remapper's Learn / MIDI / Choose / Add row stays at the top while the
  cards scroll,** the status and drafts above it with it; so do Map Action's, a Touch Zones
  zone's and the 3DOF Lean lists'. With a pad, LB and RB jump between the row and the cards,
  back to the card you were on.
- **Scope and curve channels come from the header.** Oscilloscope, Trigger Scope, Vectorscope,
  Response Curve, Vec Response Curve and Two-way Response Curve use the `- n +` stepper in the
  header, like Delay, Average and DC Filter. The `Ch + -` row under their graphs is gone.
- **The scopes' setting rows were rebuilt** as value pills and switches in groups that share a
  row while the width holds them. The time window is a slider that takes the room its group
  has. The Oscilloscope's plot can no longer be squeezed narrower than the controls under it,
  and it has a `Sync` button next to Freeze: the view starts where the first channel rises
  through its middle level - taken from the recent signal, so a wave riding on an offset
  syncs too - and a repeating wave stands still instead of running across the plot.
- **The Response Curve family's settings were rebuilt.** The Log/Exp slider stretches with
  the graph, as tall as the Abs and Snap icon switches at its right end (the Two-way curve
  also has a small `vec` button there), with Log and Exp in the controls' font. Range, grid
  and trail numbers are value pills, in groups that share a row while the width holds them
  and wrap when it doesn't; in Abs mode only the upper ends of the ranges are shown. The
  graph switches are in the header: `grid` (new: takes the grid lines off), `scaled` and
  `labels`, with Save, Load and Reset beside them as drawings. The Two-way curve's Up / Down /
  Hyst are one joined pill, the hysteresis and peak hold's ↕ ↑ ↓ joined pills, Start ↑ a word
  switch, and its crossing time a pill wearing a stopwatch and `⇌`. Its lanes are in colour:
  Up in the signal's colour, Down in its opposite - blue for the stock red - half see-through
  and a little thicker for the lane being edited, fainter for the other, so the trail riding
  a lane fills it where the signal has been; the band and arrow wear the colour of the lane
  the signal is on.
- **Moving Log/Exp no longer changes the curve you set.** The slider used to leave the points
  where they were on the graph, which changed the input/output pair each stood for. Each
  point now moves on the graph so it keeps the same input and output - every lane's, and set
  with a pad or Reset to default as well as with the slider; only the shape between points
  follows the scale, and setting the slider back returns them to where they were.
- **A Response Curve's In / Out range reads in the units its axes do:** a motion sensor's
  view in °/s or G as value pills like the plain range's (they were bare drag fields on a
  row of their own), and an axis that ends on a feedback pin in that pin's own units - a
  haptic's pitch in Hz, its strength in dB, a rumble's share in % - dragged and typed in
  them, where it said 1.00 for full strength.
- **Feedback pins read in their units.** A Response Curve whose output ends on a feedback
  pin - a Feedback Control's inlet or a pad's own - labels its Out axis and its dots in that
  pin's units: Hz for a haptic's pitch (the Switch Pro's table or 80-500 Hz, as the pad
  says), dB for its strength, % for a rumble motor, 0-255 for a light bar, zones, forces and
  effects for an adaptive trigger. A Knob driving one reads its value in those units too and
  takes the pin's name until it is named by hand, and a curve a Knob feeds reads its In axis
  in them as well - Hz in, Hz out (fed by a stick or a Constant, In keeps its own scale).
- **The Envelope follows the frame its corner grip is dragged to.** It carried a resizable box
  of its own with a saved size, inside a module that was already resizable, with six stacked
  rows under it costing the same height whatever the frame looked like. The graph now takes
  whatever the rows don't need and the whole width; its rows are one block tall, so every
  block the grip hands the module goes to the graph, and a frame too short for them grows
  rather than eating the curve. The sustain level is a rail of the graph's width under it,
  and the groups of settings - the unit (`ms | s | Hz`) and the length it counts, as a pill
  taking the rest of its row; the three behaviours; the grid divisions and snap; what the
  grid shows - fill the width, one band with hairline separators in a wide frame, wrapped into
  more in a narrow one. The behaviour switches are drawings - a magnet for snapping, the
  flat-topped shape of a hold, an arrow out and back for bouncing, a ring for looping - with
  their names beside them when the module is wide enough. `grid` and `labels` are two small
  switches against the header's right edge. With `labels` on, the pointer (or the gamepad
  cursor) over the graph shows when that is and the level that comes out then, as on a
  Response Curve; the times along the grid are on the bottom edge, and each point paints its
  level beside its dot, hovering one giving the level and where along the envelope it falls.
  It starts at 280 by 252, its pins drawn short on the canvas (Trig, the full word on hover),
  and every pinned piece keeps the id it was pinned by.
- **The Area Mapper, Touch Zones and Virtual Menu look like the other modules.** Their
  settings are value pills, joined segments and lit word switches laid out in bands that
  wrap to the module's width, where they were checkboxes, bare number fields and dropdowns
  of every size. The Area Mapper's fold under headings - Input and overlay, Layers, the
  selected border (its name in the heading), the selected cell (its icon, name and haptic,
  the click tone as pills), Press mode - saved with the patch. The Virtual Menu's header
  keeps its icon and name; Ports / Mapping, suppression, Radial, its colours and Position
  on screen are its body's first band, under "Menu", then "Pointer and selection". Touch
  Zones' mode, Split pads and colours share one band. The mapping cards' Learn / Choose… /
  Add row on all three has the Remapper's full-size buttons. Pinned rows look as
  they did.
- **The Area Mapper's analog mode is a widget of its own,** pinned apart from the layer tabs
  and colour. Its settings always take their room - two bands, the ramp's cell too under
  fixed PWM, greyed - and while it is off one outlined "enable analog" button covers that
  room, so turning it on, or switching how it pulses, changes nothing's size: on the layer
  row, Analog grew a pinned row by its settings every time it was pressed. The selected
  cell - its icon and name, and its haptic - can be pinned too, and its tone settings are
  always there, greyed until the haptic is on, for the same reason.
- **Vec Reshaper's settings are pills too,** Gain / Boundary and 4-way / X-mirror as joined
  segments, with what dragging a point does written in the curve's corner; Audio Stream
  Haptics' capture choice, Swap, Split L/R and Pure tones are word switches where they were
  checkboxes, and so is Feedback Control's "override game feedback" (shortened to "override"
  in a narrow header).
- **Gyro to Stick Rotation was rebuilt in the house style.** Its live circle is the module's
  surface, sized by the corner grip, and the settings beside or under it are strips and value
  pills: the stick and the turn as two strips, Absolute and Relative as one, Sens with an
  `invert` switch, and Takeover's speed and outer zone greyed while it is off. Each group
  still pins on its own.
- **Network Send and Receive use compact rows:** small labels in one column, and port, rate,
  failsafe and feedback as value pills the width of the row.
- **3DOF to 2D's Player and World are JoyShockMapper's PLAYER_TURN and WORLD_TURN,** by
  the JSM module's maths, which is JSM's line for line. Player keeps the pad's own pitch for
  Y and takes X from the turn about gravity, yaw and roll both counting, relaxed by JSM's
  60° buffer but never more than the pad is turning; it was a world-style split before, so
  it feels different - held on its side, a turn about gravity is pitch, as in JSM. World's Y
  is the pitch axis laid level and normalised, fading as the pad goes onto its side; it
  weakened as the pad rolled and never faded. Hold offsets still name which way is down.
- **3DOF to 2D's settings stopped being a pile of boxes.** They are value pills, strips of
  cells and switches in bands, in categories that fold under their headings, saved with the
  patch: the 3D preview; 2D Output mode - the Pointer and Steering rows, each mode's cell with a
  drawing beside its name (the turn Pitch+Yaw and Pitch+Roll take X from, a figure for Player,
  a globe for World, a compass for Orient; where the cells are narrow, Pitch+Yaw and Pitch+Roll
  say the half the drawing doesn't), Steering's own settings (exclude Y, recenter, reset ease)
  straight under the Steering row, the neutral hold and roll mix, then Edge turn set apart by a
  rule and greyed rather than hidden when a mode has no use for a number; Orientation output
  (pose source, rotation scale, drift and auto re-center) and Invert Axes (Gyro and Accel side
  by side while the width holds them), set up once and folded to start with; and Lean - the
  threshold with its live reading, and the Lean Left and Right lists in the Remapper's style,
  each with a bar under it that sets its height. The live readings are painted rather than laid
  out, so the module doesn't twitch as the pad moves; its gamepad-navigation elements and
  their order are unchanged.
- **3DOF to 2D's gyro inputs are Roll, Pitch and Yaw,** the turn each axis is, and its
  Orientation output is "Orient", which no longer widens the module. Saved patches are
  renamed when they load; the wires stay.
- **RWS Aim's settings are in categories,** each folded and unfolded by its heading: "Real
  world calibration and scale" - the calibration values (mouse scale, stick speed, gyro scale)
  under one caption, the output sensitivity under another, Real World Scale with its name in
  full sharing its row with the gyro and stick V/H biases where the module is wide enough, and
  the calibrate button; "Heading rotation preview" (folded until wanted), whose ruler takes the
  width the module has - its end labels anchored inside the edge, where they were cut in half -
  and which always draws its degree labels; and "Flick stick". The constants are value pills in
  groups that share a row while the width holds them. The folds save with the patch, and the
  header controls sit at the module's right end, as every module's do.
- **JSM Config's tabs are tabs.** They are drawn the way the app's own tab bar draws its tabs,
  the one in front joined to the editor under it; when there are more than fit, the strip
  scrolls - by its scroll bar, the wheel or a trackpad's two-finger scroll, on the canvas and
  in Easy mode - and fades out at the end that has more, and with the last tab in front the
  `+` after it shows. The active tab's name, load and save and the tune switch are a row above
  them, the name field taking the row's spare width. A bar between the editor and the tune
  panel shares the room between them - dragged, it keeps its share when the module is resized;
  double-click resets it - whether the panel is below or beside the editor, and the panel's
  placement is one pill with its dropdown, `Hide` among the choices. A tune panel with more
  faders than room scrolls. With a gamepad, the pane being driven wears an accent frame and
  the other is dimmed; only a word in the toolbar said which before.
- **JSM Config is calibrated on the overlay too, the way RWS Aim is.** The tune panel's
  "Calibrate RWC" section, a smaller copy of the same procedure, is a button now that pins
  the Real World Calibration widget to the config overlay, or says it is already there. The
  overlay offers Mouse and Stick, named as the config names them, and a Finish rewrites
  `REAL_WORLD_CALIBRATION` or `VIRTUAL_STICK_CALIBRATION` in the active tab.
- **The Controller 3D settings stopped taking six rows of slider.** The drawing numbers -
  view angle, alpha, highlight fade, touch sensors, motion cue and x-ray - are value pills in
  bands, the model picker sits on a painted caption at the row's width, and the palette fold no
  longer wears an emoji: `keep colours` is a two-state button. What the rows used to take in
  height, the pad now has. Its Orientation input reads "Orient".
- **The 3D viewer's colours are pills that wrap,** each with the part's controller icon (or a
  word) and its swatch, outlined so it shows on the pill, inside the module's width - the
  Buttons row of seven swatches widened the module when Colours unfolded. Colours folds by a
  section heading, saved with the patch.
- **Colour presets for the 3D viewer, and the pads in their own colours.** A preset picks the
  model's own colours, a plain grey, or one you saved: Save… opens in the user models folder,
  under the model's `presets`, and what is saved there is listed. The models' own colours are
  their launch colourways, where most were a dark grey stand-in: Jet Black DualShock 4,
  Indigo GameCube with its stick rims in their sticks' colours, the WaveBird in the GameCube's
  colours, neon blue and red Joy-Cons (on the grip too), black Switch Pro, a soft off-white
  Xbox 360, black Xbox One, and the Steam Controller (2026) matte black with the Steam Deck's
  grey-on-black buttons. Face buttons are black under their coloured letters and symbols; a
  Joy-Con's SL and SR and any pad's paddles are the bumpers' colour; the Xbox One's battery
  cover is shell, where it was taken for a white LED strip.
- **The 3D viewer has no background by default,** on the module and on a pin: the pad stands
  on whatever is behind it. A pin's style can still give it one.

### Fixed

- **An overlay opens with its widgets in place.** On the frame the info or config overlay
  opened, a pinned row came out at a guessed size and jumped into place a frame or two later.
  That first frame is now laid out until its widgets settle before it shows, and a frame drawn
  while the window is still being moved onto its monitor shows nothing.
- **A Macro Output wired into 3DOF to 2D's Reset no longer freezes the patch around it.** A
  Macro Output runs after every module that can drive its ports, and 3DOF to 2D can (its Lean
  cards): wired back into it, that made a loop, and the order fell back to the order the
  modules were made in for everything after it. Modules then read inputs not worked out yet
  that tick - the Macro's ports read as nothing, so a Selector on them never came on, the gyro
  it gated stayed still (as if Reset were held) and an RWS Aim flick switched by it stayed
  off. Where a wire already runs from the Macro into the module, the wire now decides the
  order, and that module's own macro values reach the Macro a tick later.
- **Gunfire no longer turns the camera by itself through the click-jolt filter.** Each click
  of a button the filter holds the gyro for holds it at the turn from just before, and a
  click while a hold still ran made it one long hold at the turn from before the first: a
  burst of fire, every shot inside the last one's hold, held the camera turning at whatever
  rate it had when the first shot went, with the gyro dead, for as long as the trigger kept
  clicking. Holds still join for a press and its release, but a run of them lasts at most
  twice the longest hold, and the next click holds the turn the pad has by then. A digital
  trigger made from the analog one at its point (the Steam Controller's and every SDL pad's)
  flipping on every report with a finger resting there is no longer taken for clicks.
- **The Steam Controller (2026) stays out of Lizard mode.** FlexInput turns it off every
  three seconds, through a handle of its own that never opened again when the pad's
  reading handle did - after HidHide cloaked the dongle under them, writes to the old one
  could go nowhere, and the pad went back to moving the mouse until the puck was replugged.
  The settings handle now opens again with the reading one, and sends both settings at once.
- **No console windows flash up as FlexInput starts.** Clearing up the virtual devices a
  previous run left behind, and installing or removing the HIDMaestro driver, ran `pnputil`
  in a window of its own each time; it runs in the background now.
- **A stick's or the D-pad's AutoMap response curve answers the pad.** Its graph is drawn by
  the two-axis curve body, which neither said where it was nor showed the pad's selection: a
  dot picked with the pad wasn't ringed, and the triggers added and took off no dots - on the
  Easy body and on the config overlay alike - while a gyro's curve, drawn by the other body,
  did all of that. The two-axis curve now works as the other does, Alt's bias handles shown
  while the pad holds bias mode too.
- **The pad adds and takes off a curve's dots where its cursor is on the config overlay.** With
  the same curve on the Easy body too, the triggers found the dots against the Easy body's
  graph behind the overlay, so a dot went where the cursor would have been over that one.
- **Zoomed-in text and icons are sharp.** Easy mode draws its layout bigger to fill the panel
  and the canvas zooms by scaling what's drawn, and both stretched text and icons rasterized
  for their size in points: twice the size was twice as blurry, worst on a 1080p screen at
  100% (a high-DPI screen rasterizes finer to begin with). Text in a scaled-up layer is now
  rasterized for the size it's drawn at, in steps of an eighth of an octave up to four times,
  and so are the button glyphs, module marks, icons and Switch pictures (a Switch's picture
  was rasterized at its size in points even at 100%).
- **Pinching a touchpad over a knob or a value zooms the canvas and leaves it alone.**
  Windows sends a touchpad pinch as the mouse wheel with Ctrl held, and a knob or value box
  under the pointer took it as a turn of the wheel.
- **Pinching a touchpad zooms the canvas on Linux (Wayland).** Only two-finger scrolling came
  through before; the pinch is now read from the compositor's pointer gestures.
- **A big tooltip in a small window no longer blinks.** One too big to fit beside what it
  explains is pushed back over it, and egui keeps such a tooltip open while the pointer is on
  its widget - but on the canvas it compared the screen's pointer with the widget's place on
  the zoomed canvas, so it closed and reopened every other frame. egui is vendored for the
  one line (`vendor/egui`).
- **Two-way Response Curve shows the crossover.** After a lane switch the output crosses from
  one lane to the other over the crossover time, but the graph's point jumped there at once;
  it now crosses with the output, dashed on to where it is going.
- **Two-way Response Curve's trail outlasts a lane switch.** It was wiped the moment the
  signal flipped lanes, whatever the trail time; each lane now keeps its own, fading on its
  own clock.
- **A bipolar curve's Log/Exp grid was off-centre with an odd number of lines.** The lines are
  spaced out from the centre, so the middle one sits on zero whatever the count.
- **An AutoMap Two-way curve's pinned rows can be edited with a pad on a layout.** Nav
  looked a layout's pin up under the AutoMap curve's own id, which no row table knows, so
  the pad reached the graph and none of the rows - while on the config overlay, which
  names it as the plain curve it runs, they worked. The AutoMap Response Curve's rows had
  the same trouble.
- **The 3D viewer draws the Xbox pad when nothing names one.** It drew the model that sorted
  first, the DualSense.
- **Gravity is JoyShockMapper's own estimate, everywhere it is measured against.** The JSM
  module (its gravity gyro spaces, motion stick, lean and steering), 3DOF to 2D's Player and
  World, and Gyro to Stick Rotation's World each low-passed the accelerometer on its own -
  half a second behind in the JSM module and Stick Rotation, one and three seconds in 3DOF -
  so after any quick tilt "down" was where the pad used to be: a turn just after tipping the
  nose up 60° read at half speed, and through a fast turn the split between turning and
  leaning meant nothing. They now share the estimate JSM reads from its motion library,
  GamepadMotionHelpers, ported step for step: the gyro carries gravity through every turn as
  it happens, and the accelerometer pulls it in - quickly while the pad is still, slowly while
  it is shaken, barely once it is close unless the pad is turning. Credited under Settings →
  Credits.
- **3DOF to 2D's Steering centres on gravity, where gravity can see the wheel.** Its
  centring (`ctr`) compared an angle in radians with a turn measured in units 35 times
  smaller, from a reference 90° off for a pad held upright: set, it pulled the wheel to full
  lock and held it there, and Player and World, which never centre, kept whatever the wheel
  had wound up to - a wheel stuck at full lock in every mode until a Reset. It now measures
  how far gravity has swung about the wheel's axis since the last Reset: the pad's own down
  in Pitch+Yaw, held upright and turned in its face like a wheel, its forward in Pitch+Roll,
  held flat and rolled. Player, World and Orient turn the wheel about gravity itself, which
  gravity can't see, so only a Reset centres them; `ctr` greys out there.
- **3DOF to 2D's Reset goes all the way.** Its ease took a fixed share of what was left each
  tick and stopped when its time ran out, a third of the way short: a pose Reset from 90°
  stopped at 33°, and Steering's X and Y kept a third of what they had. Both land on zero.
- **A Steam Controller hidden by FlexInput reached Steam Input again after a restart.**
  Hiding a controller stops programs opening it, not ones that already had - and Steam opens
  a Steam Controller the moment FlexInput's exit unhides it, so the next start's hide left
  Steam's handle working and the pad drove the game twice until the Puck was replugged.
  FlexInput now replugs a controller in software the first time it hides it (a disable and
  re-enable, re-enabled by the helper's watchdog if anything goes wrong in between), which
  closes every handle; the hide then lets only FlexInput back in.
- **Gamepad navigation takes each pad's calibration.** It read the pad raw, so the
  Calibration window's settings stopped at the patch: a trigger pressed at half its travel
  whatever its range and digital point, a stick's centre and deadzone were ignored, and the
  gyro cursor crept with the gyro's bias. Navigation, its cursor and the phase tuner now take
  each pad as its patch does - from its node on the tab in front, else the calibration the tab
  remembers for it or its type's default: sticks centred, scaled round and deadzoned; each
  trigger read within its range and pressing at its yellow pin - but no nearer rest than a
  third of the way in, as a pin at rest lets go only at exactly zero and a pad resting a hair
  off it would hold the trigger down - with its hysteresis and debounce (on or off, "Digital
  triggers" only decides the patch's button), and a trigger whose axis stays at zero while
  its button presses read as the button; the gyro without its bias, through its orientation
  and noise floor. A gamepad shortcut with a trigger in it presses at the same point, where
  it took the pad's own flag, which can fire at the first touch.
- **Navigating the config overlay with a pad sent the navigation to the game as well.** The
  focused pin's inputs pass through to the game so a tweak can be felt, and a pin that reads
  the left stick, or one that passes the whole pad, let the d-pad and stick doing the
  navigating through with them. What the pad is navigating with - the d-pad, the face
  buttons, the bumpers, Back and Start, and whichever stick is walking or editing - is now
  kept from the game while it does, passthrough or not. A calibration sweep still lets the
  stick and the pad's turn through; only its Finish and Cancel are held back.
- **A pinned JSM editor scrolls with the wheel or a trackpad.** Only its scroll bar moved it.
- **Pinned mapping cards stay inside the layout while it's edited.** A Remapper or a list of
  mapping cards pinned to an Easy layout scrolled partly out of view drew over the header
  above it while the layout was being edited, cut only to its own frame.
- **A folded module drew its own body across its name.** A collapsed node's body still runs,
  shifted up under the header's clip, so a folded Dropdown put an option over "Dropdown", a
  folded Oscillator its phase number over "Oscillator", a folded knob a slice of its dial
  across the header - and what is drawn is also clicked: a folded Envelope's graph handles
  sat in the space above the frame, out of sight, and answered the pointer there. A folded
  module paints nothing but its header (and, for a Knob, Constant or Readout, its number
  under it) - every module, from one place.
- **Dragging a Combiner's row moved the port but left its settings behind.** Two of the
  Combiner's settings are stored by port number — the merge policy a port's pins follow unless
  a pin says otherwise, and a pin pinned to one particular port. The engine reads ports by
  position, the lowest one offering a pin wins, so after a row was dragged down the device
  that moved kept the policy belonging to the slot it landed in, and a stick pinned to a
  controller was suddenly pinned to whatever took its place. Both now follow the port.
- **Dragging a Dropdown option two rows bounced it back where it started,** because the second
  step was counted from the row the finger was on rather than from the option; and the
  selection now follows the option, not the slot, since the engine outputs whatever sits at
  the selected index.
- **A Constant kept a long number.** The box read its value through a 32-bit float, so an
  eight- or nine-digit number was rounded on the way in and then looked frozen: at that size
  the gap between neighbouring 32-bit floats is wider than the drag step, so every drag stored
  nothing. The box now keeps the number as it is stored, moves it in whole resolution steps,
  and clamps at ±1e12, with the limit and the 32-bit reality in the hover text.

## [0.17.1] - 2026-11-10

### Added

- **Rumble for old force-feedback pads, without their driver.** Some older
  DirectInput pads — a Saitek P2600 Rumble Force Pad, for one — drive their
  motors through the USB force-feedback protocol (HID PID), and Windows often
  registers no effects for them, so DirectInput (and SDL with it) reports no
  rumble at all. FlexInput now reads that interface from the pad's own report
  descriptor and plays it directly. A raw pad's node shows **Rumble test**
  when it finds one: it plays each force-feedback channel in turn, you say
  whether the heavy motor, the light one, both or nothing answered, and from
  then on rumble sent to the pad plays through it — on the P2600 both motors,
  each on its own. Only rumble pads are driven: a wheel or joystick whose
  effects have force axes is left alone, since a constant force there pushes
  the stick. Each effect runs two seconds at a time and is restarted while it
  should keep playing, so the pad falls silent soon after FlexInput stops. When
  SDL can't rumble a raw pad, the log now says so once.

### Fixed

- **Saving over an existing file no longer freezes the save dialog.** Picking
  an existing patch or workspace and pressing Save could leave the dialog
  stuck: Windows' "replace it?" prompt opened but never appeared, so the dialog
  sat disabled behind a question nobody could see. Windows shows a new dialog
  only once the app has gone quiet, and if any FlexInput window needed a
  repaint while a dialog was up (another window due a frame at the moment Save
  was pressed was enough), the app asked to repaint it again every time Windows
  had nothing else to do, until the dialog closed. That repaint now waits until
  the dialog has closed, so the prompt shows, and the app no longer burns CPU
  while a dialog is open. The same applied to every file dialog and
  confirmation box FlexInput opens.
- **Original Joy-Cons work without "Route pads through SDL", SL and SR
  included.** FlexInput took a first-generation Joy-Con for a Switch Pro
  Controller and read it with the Pro's button layout, so it barely worked
  unless every pad was routed through SDL — and there, a pair merged into one
  pad and SL/SR were missing. Each half now appears as its own **Joy-Con (L)**
  or **Joy-Con (R)**, read through SDL by default: stick, buttons, Capture or
  Home, motion and rumble, with SL and SR on the same pins as a Joy-Con 2's,
  so they map like any button (and a JSM config's `LSL`/`LSR`/`RSL`/`RSR`
  reach them). The two halves combine the way a Joy-Con 2 pair does. A patch
  wired to the old merged pad needs its halves picked again. NES and Famicom
  controllers for Switch Online, which share the Joy-Con's ids, are read as
  generic pads.
- **On Linux, joycond's combined Joy-Cons are a Joy-Con pair, with Capture and
  SL/SR.** The pad joycond makes of two halves was read as a Switch Pro
  Controller and lost its Capture button and all four rail buttons. It now
  shows as **Joy-Con pair** with every button, SL and SR named by side. It has
  no motion: joycond forwards none, and while the halves are combined it keeps
  them to itself. For gyro, use the halves on their own and combine them in
  FlexInput. A single Joy-Con that SDL reads through the kernel's driver is
  now read upright, as on Windows, rather than sideways.
- **Joy-Cons wear Nintendo glyphs.** Joy-Con 2 halves showed Xbox button
  glyphs and an Xbox icon on their node. Both generations now show the Switch
  glyphs and labels, their own half's silhouette as the device icon, and SL/SR
  glyphs on the rail buttons with a small L or R saying which half.

## [0.17.0] - 2026-11-07

### Added

- **A probe for what a pad actually puts on the wire.** `hm_report_record` sits
  on every gamepad connected at once — a physical pad, FlexInput's virtual pads,
  another emulator's — for a few seconds, then prints byte by byte which bytes
  move, how far and how often: the counters, the clocks, the noise, the report
  rate. It tells a virtual pad from a physical one by the MAC it answered with
  at pairing. Running a real pad beside a virtual one is how the fix above was
  found, and it's the shortest way to see why a game takes one pad and not the
  other. `hm_feature_dump` labels each pad physical or virtual now too.
- **A persona probe for when a pad deploys but nobody can see it:**
  `cargo run -p flexinput-virtual --example persona_probe -- virtual.usb.dualsense_edge`
  attaches one persona on its own, says whether the host controller took it and why
  not, and can hold it plugged in (`HOLD_SECS=30`) so Device Manager can be looked at
  while it's there. Each persona prints the serial and pairing MAC it answers with,
  since a pad sharing either is a pad a host may fold into its neighbour, and
  `--list` asks only what the controller has imported, so a running app's own
  personas can be inspected. A persona deploy never reaches HIDMaestro's helper log
  at all, and stderr is lost when the app starts from a shortcut, so this is the
  only way to ask the question directly.
- **Each trackpad's swipe is something a mapping can read.** `touch1_swipe_up`,
  `touch2_swipe_left` and the rest of the eight are derived inside a Remapper /
  Map Action node from the touch field's position pins: the direction a finger
  travelled, once it travelled 0.18 of the pad — the same line a Touch Zones
  swipe trigger draws — latched for the rest of that touch, so sweeping a thumb
  across the pad fires the direction it went rather than every one it passed
  through. Beside them `touch1_swipe_x` / `_y` and their field-2 siblings are the
  pad's own area made bipolar: how far off its centre the thumb sits, half the
  way to one edge being +0.5 and half the way to the opposite edge −0.5, dead
  centre asking for nothing, and following the thumb live rather than tallying
  where it has walked — which is what a card takes in the Analog mode to aim a
  cursor or a wheel, and what makes either half of the pad push its target the
  other way. A pad with two trackpads of its own (a Steam Controller) gets a
  gesture per pad, since its two fields ARE its two pads; a pad with one gets a
  gesture per finger. They are chosen from the Choose picker rather than learned:
  Learn captures a held button, and a swipe is a movement. The Steam Controller's
  board now carries both pads' rows under its touched/clicked cells, each pad's
  two axes beside its four arrows, and a swipe is an input only — the touchpad's
  analog swipe OUT stays the other way round.
- **Any mapping card can send an analog input at a pointer or a wheel.**
  `mouse_x` / `mouse_y` (a pointer velocity), `scroll_x` / `scroll_y` (the
  wheel's rate) and `trackpad_scroll_x` / `_y` (its smooth-scroll channel) are
  outputs an Analog-mode card drives, and the picker's rate OUT column — those
  cells, marked analog-only so they grey out until the card has an analog input
  to take a magnitude from — now sits right of the mouse cluster on EVERY board
  instead of only Touch Zones' variant. A card's single input has no second axis
  to fill, so the XY `mouse` pin stays a zone's: a zone has a deflection in both
  directions. The velocity a full deflection asks for is the number a Touch Zones
  relative zone already emits at its default sensitivity, so a swipe across a
  pad and a drag in a zone move the cursor alike, and the keymouse card's own
  sensitivity slider stays the single dial that tunes pointer speed; the wheel is
  capped at twice what one full deflection asks for, however many cards push it,
  past which it stops being aimable. A pad's bipolar axis rests at its centre
  rather than holding a button's state, so it is gated the way a stick's or an
  IMU's axis is: by default a card counts from halfway out — half the way from
  the pad's centre to its edge — and the card's own threshold moves that line
  shallower or deeper. A rate has no digital side either, so a card in Normal (or
  Short / Long / Double / Hold) that is held sends the rate ONE full deflection
  asks for rather than a bare 1.0 — which for a pointer velocity is a cursor off
  the screen — leaning the way its input does, since these pins are bipolar and a
  pad pushed to the left has to move the cursor left. The card's Analog mode is
  where how hard the pad is pushed starts to matter.
- **A Steam Controller's swipes wear its own pad's shape, and say which pad.**
  The swipe glyphs came from the PS5 set, whose touchpad is a wide bar; this
  pad's are rounded squares, closer to the PS4's, which is the set its touched,
  clicked and pressed cells already wear — so its swipes do too, its OUT
  included. And since one arrow glyph means either pad, every chip naming one
  wears an `L` / `R` badge in its corner, the way a Virtual Menu target wears its
  eye or its check — on the card, in a body's chord row, and in the picker's
  header preview of what's picked so far. That last one needed the picker asked
  the same question in both places, which it hadn't: the board drew a touchpad
  cluster cell in the pad's dialect while the header drew it in the keyboard's,
  so the pick lost its art and its letter the moment it was made. The board
  captions its cells "pad L" / "pad R", and a swipe chip's hover says it in full.

### Changed

- **Opening another window unpins the main window.** A pinned (always-on-top)
  FlexInput covered every window it opened, so a file or folder dialog, a
  sub-patch editor, an Explorer window or a link's browser came up behind it,
  out of reach. Opening any of them now turns the pin off, the way entering the
  Alt+Tab switcher already did; pin again when you want it back. Opening a
  sub-patch editor that's already open also brings it to the front, where
  before it stayed wherever it was. On Linux this holds on Plasma, on X11
  desktops and on GNOME alike: the pin is dropped before the window opens, so
  even a file dialog, which holds FlexInput up until it closes, comes up on top.
- **A Steam Controller's finger dots show how hard they press.** In the 3D and
  2D controller viewers each trackpad's dot is as opaque as the finger presses,
  over the sensor's whole range rather than up to the click (the pad's own
  highlight already shows the click), never fading out entirely on a touch too
  light to register. A clicked trackpad now lights at half strength, with the
  dot drawn over it, so the dot no longer disappears into the pad's highlight.
  That goes for every touchpad, a DualSense's too; pads that sense no pressure
  keep solid dots.
- **The 3D viewer's X-ray point is a setting, and half by default.** "X-ray
  under" sets how little of a pressed input has to be in view before it shows
  through the shell: 50% now, where it was a fixed 5%; 0 turns X-ray off.
  Inputs that only peek out past the shell, like a Steam Controller's lower
  back buttons, never got under 5% and read as barely lit at a small size. A
  pinned copy can set its own in its style strip.
- **The HIDMaestro driver is 2.1.0.** It is the first new driver build since
  2.0.0, and the change is in how frames reach a game: the driver host now runs
  at high priority, so a busy CPU no longer holds a virtual pad's reports back
  for tens or hundreds of milliseconds (upstream measures a DualShock 4's worst
  stall under load at 360 ms before and 1.4 ms after); reads waiting for a frame
  are served from the frame just cached rather than the next one; frames can no
  longer complete out of order; and the per-frame locks no longer cost system
  calls. FlexInput writes its frames the 2.1.0 way too: a frame written while
  the driver is still busy with the last one is handed over instead of costing
  a kernel call (measured here, a pad's per-frame wakeup drops from 367 ns to
  12 ns whenever the driver is busy, and stays as it was when the driver is
  waiting), an Xbox 360 pad's XInput doorbell rings only while something is
  waiting on it, and the driver no longer signals back every delivered frame,
  which nothing in FlexInput waits for. A frame's sequence number also never
  lands on 0, which the new driver reads as an empty section. The report
  encoding itself — the vendor block's counters, clock and noise, the pinned
  bytes, the personas' answers — is FlexInput's and stays exactly as it was.
  The first start after updating reinstalls the driver once, which re-creates
  the virtual pads; a newer driver another program installed is kept, and
  PadForge's HIDMaestro 2.0.3 runs on this one.
- **A Steam Controller read off its own reports calls its controls what they
  are.** The raw-HID reader copied SDL's names, and SDL's names are slot numbers:
  its driver sends the three-dot button as Misc 1, the right trackpad's click as
  Misc 2, the stick caps and the grips as Misc 3–6, because that is where SDL
  happens to put the controls of a pad it reads. The pad has no Misc slots, and
  on every other pad those slots mean something else entirely, so the buttons
  now come out as Capture, Touchpad 2 Click, Cap Sense L/R and Grip Sense L/R —
  which also means a mapping written for a Switch Pro's Capture button works on
  the three-dot button, which is what it is beside. A pad read *through* SDL
  keeps the Misc names, because that is what SDL reports, and the layout a pad
  gets follows whoever reads it (`layouts::SteamNaming`). Patches saved against
  the old names are rewritten — the ports of the pad's node and the cards of the
  nodes that read that pad, and no other pad's Misc buttons, which are genuinely
  its own. The icons, the legends, the Choose picker, Learn's capacitive-sensor
  mute, the calibration window and the 3D model answer to both namings, and the
  picker's Misc row for this pad is now its two stick caps and its two grips.
  A JSM config reaches the same controls by either name: `MISC1`…`MISC6` read
  SDL's Misc slot or the pad's own name for the same control, whichever route
  the pad came in by, and `LTOUCH` / `RTOUCH`, which used to never fire, now read
  the stick caps. The pad's own names never take a button's JSM name from it —
  Learn on Capture still writes `CAPTURE` — so only the grips and the right
  pad's click are named by their Misc slot. And `CAPTURE` itself is the
  three-dot button alone: JSM's CAPTURE is the touchpad click only on a pad
  with no Capture button of its own, a PlayStation pad, and a binding on it no
  longer swallows the left pad's click either, which still passes through. The
  Choose picker's JSM board greys that click on this pad rather than writing a
  `CAPTURE` that would read a different button.
- **Both trackpad clicks press a virtual DualSense's touchpad.** A DualSense
  report has ONE touchpad click, so a Steam Controller passed straight through
  onto one had nowhere to put its right pad's click: the button came from the
  left pad alone, and clicking the right pad did nothing while its finger moved
  the pad's second touch point. A pad's second click now bridges onto a
  destination that has one click pin, and the engine combines the two rather
  than letting the first writer win — which for a button is an OR, and is how a
  real touchpad is clicked wherever on it the finger sits. A destination with two
  click pins gets no bridge, so a pad passed to a pad keeps its pads apart.
- **A Steam Controller's home button wears its own glyph.** The Steam icon set
  had glyphs for the buttons the pad has that nobody else does and let the rest
  fall through to Xbox's, on the reasoning that its face buttons are lettered the
  same. Guide was in that leftover group, so its icon — in a legend, in the icon
  picker — was the Xbox logo for a pad that prints the Steam logo on the button.
  It now comes from the pad's own `controller_icon_outline.svg`.

### Fixed

- **A trackpad's outer deadzone is dead.** On a Steam Controller the band
  inside each trackpad's edge read as the edge itself, so a thumb resting against
  the side, or the hand round it, still touched the pad and pushed it all the way
  out. Now a touch landing in the band doesn't count: no touch, no press, nothing
  for Touch Zones, the Area Mapper, swipes or a click's analog side to see, until
  the thumb comes inside the live square. A touch that started inside goes on out
  over the band, held at the edge, so a swipe isn't cut off halfway, and a click
  counts anywhere. **Offset** widens the band on the pad's grip side, where a thumb
  gets close first. The Calibration window shows a touch that doesn't count as a
  grey ring, out of the trail.
- **A widget taller than the Easy body no longer flickers under gamepad nav.**
  Selecting one scrolled the body up and down every frame, trying to show its
  top and its bottom at once. Now the body shows the widget's top and moves on
  only as the focus inside it — a Remapper card, its Learn button, a field —
  goes past the edge, the top going out of view to make room. A card taller
  than its pinned list no longer flickers the list the same way, and the list
  scrolls to its own edges rather than to wherever the body happens to cut it.
  The highlights inside the body — a card's ring, the Learn / Special / Add
  ring, a field's ring and its label — are cut off at the body's edge like the
  widget under them, where they used to hang over the preset bar and the I/O
  panel once scrolled out of view, and they keep up with a scroll instead of
  trailing it by a frame.
- **Gamepad nav goes where the stick points.** Moving between the Easy body's
  widgets weighed their centres, so a wide widget straight below — a Touch Zones
  pad under two curves — lost to a narrower one further down whose centre lined
  up better, and was skipped. Now the next widget is the nearest one whose edges
  line up with this one's that way, and something off to the side counts only
  within 60° of where you pushed. A walk keeps to the lane it came in on, the
  way a text cursor keeps its column: down onto a wide widget from its right
  side, the next step down goes on from the right rather than from its middle,
  and back up returns the way it came. The stick and the D-pad also go
  diagonally (a diagonal push, or two D-pad directions pressed within 60 ms of
  each other — a straight press waits that long for the second before it
  moves, and steps at once if let go of first): down-right is the widget
  that's both right and below. The Choose picker walks its board the same way,
  so X to Y on its pad is one push up-right instead of a detour by way of
  something in line with Y, and up from the space bar goes back to the key you
  came down from instead of to B over its middle; so does the config overlay.
  Arriving on the topmost widget scrolls the body all the way up, showing the
  titles over it, as long as the widget still fits whole under them.
- **A virtual DualSense now carries the rest of its report.** A real pad writes
  more into each one than sticks, buttons and motion: a rolling sequence byte, a
  second 32-bit counter beside it, the IMU's own 3 MHz clock stamped twice a
  report about 2 ms apart, a few vendor bytes that never change, and 8 bytes of
  noise at the end. FlexInput left all of that at zero — the profiles declared
  the sequence byte and the clock, and the encoder never looked at either. A
  game reading the gyro straight was fine, which is why aiming worked and hid
  the rest. What broke were the features that *integrate* motion, working out
  how far the pad has turned since the last report rather than how fast it's
  turning now: a report that never changes its counters reads as one frame
  replayed forever. **Weapon Control** in Modern Warfare is how this surfaced,
  and it now engages on a virtual pad as it does on hardware. Both counters
  advance once per report; the clock comes from a real clock rather than a
  per-report step, so a pad publishing at its own rate still tells the truth
  about elapsed time; the noise tail moves as hardware's does; and the bytes
  that are static on hardware stay static at what hardware holds. A DS4, or any
  output whose profile declares none of this, is untouched.
- **The persona with audio answers a game's questions about the pad the way a
  pad does.** Its motion calibration was a synthesised identity table and its
  firmware block came from a different pad; both come from a real wired
  DualSense now, so a game scaling the gyro by what it reads lands on the same
  degrees-per-second and g as hardware. Its gyro biases are not that pad's,
  which described its own sensor at rest and would have read as a still persona
  turning half a degree a second: they are a count or two, never the all-zero no
  real pad answers, and the persona adds every offset the table implies back
  onto each report, accelerometer included — so a game that calibrates reads
  exactly the motion FlexInput sends, and one that doesn't sees less than a real
  sensor's noise. The patch report carries the firmware
  line and the pad's own MAC where the real one puts its own, instead of 64
  zeros, and two reports real hardware answers with an otherwise empty body,
  `0x81` and `0x83`, are answered rather than refused — nothing real refuses
  them. The plain virtual pad path keeps HIDMaestro's own answers, unchanged.
- **A virtual DualSense Edge carries the vendor block like a DualSense does.**
  The vendor-block entry above reached the base pad's profiles only; both Edge
  profiles still held bytes 12–15 at zero, left the noise tail empty, and pinned
  49–52 to a constant 0x80 on the belief that it marks the pad's active profile.
  Nothing
  that has actually read the pad treats that region as meaningful: Sony's own
  Linux driver lays the report out with `reserved[4]` at 12–15, `reserved3[12]`
  at 41–52 and `reserved4[8]` at 56–63, the Edge included, whose only
  input-report difference from the base pad is the four back and Fn buttons in
  byte 10 — while a measured wired base pad stamps its IMU clock's second half
  at exactly 49–52, stepping 12000 ticks a report. A pinned field there is
  worse than a zero: differenced, it reports one frame replayed forever, which
  is the very thing that had refused the base pad. The pin is gone and the Edge
  declares the same fields now, so **Weapon Control** engages on an Edge persona
  as it does on hardware. And the reports an Edge declares that the base pad
  doesn't — 0x60–0x65, 0x68 and 0x70–0x7B, the profile and remapping block — are
  answered instead of stalled, since a pad never refuses a report it declares
  itself; their real contents aren't known, so each body is empty, the shape of
  a pad with no remapping stored. What's inherited from the base pad rather than
  read off an Edge is said in the profiles too: the base pad's static vendor
  bytes stay unpinned there, because inventing an Edge's values would be no
  truer than zeros.
- **Switching a pad to its Audio & Haptics variant deploys what replaces it.**
  The checkbox used to be a trap: pick a virtual DualSense Edge, tick it, and the
  Edge went away without the persona taking its place — nothing in Windows, and
  nothing in the log beyond a line on stderr. A switch re-points one node, so the
  same frame asked the deploy worker to build the persona and to unplug the pad
  it replaces, in that order, and the persona's attach went first, while the old
  pad was still plugged in and Windows was re-enumerating around it. The attach
  is deliberately one attempt with no background retry, so losing that race ended
  with a persona that had never attached sitting in the pool pretending to be
  deployed: the per-frame reconcile counted the node as satisfied, so it never
  retried, and the pad's own refusal was never shown anywhere. The teardown is
  now queued ahead of the build, the attach is tried three times with a short
  wait between tries, and a persona the controller still refuses reports the
  reason instead of posing as a device — you get "deploying failed: …" rather
  than a pad that isn't there. Only the attach is retried: a host controller
  that can't be set up — its install failed or was declined — fails the same way
  every time, so it says so at once instead of asking again. One hazard found
  on the way: a device build that
  returned nothing fell through the kind table to a `panic!`, which ran on that
  same deploy worker and took it down, after which every later deploy was
  accepted and silently never run; such a build now yields a stand-in that keeps
  the node's identity and says what went wrong.
- **FlexInput stopped hiding its own Audio & Haptics pad from games.** The HidHide
  blacklist is built from a pad's USB vendor/product ids, and a persona answers to
  exactly the ids of the pad it imitates — its HID node is indistinguishable from a
  real Sony pad's, and because we fix the persona's USB serial, that node's instance
  id is the same every session. So once one of ours fell inside a hide target, it was
  masked from every game, every launch, forever, while FlexInput itself plugged it in,
  enumerated it and streamed to it perfectly: the pad looked deployed in the app and
  absent everywhere else, and toggling the checkbox read as the deploy having eaten
  the device. The instance scan now refuses our own composites and any node hanging
  off one, and the entry already sitting in a sticky keep list is released by the
  next apply. Underneath it, the question "is this HID node ours?" now answers when
  asked by PnP instance id and not only by the device interface path it was written
  for; asked the wrong way it always said "not ours", which is how the entry got in.
- **The census test that failed whenever our own personas were attached** now asks
  the ownership question both ways — a node carrying a serial we minted must read as
  ours, everything else must not — so it holds with personas deployed as well as
  parked.
- **Two personas no longer answer with the same pairing MAC.** The last bytes of
  a persona's MAC came from its *index*, and a workspace's DualSense persona and
  DualSense Edge persona are both index 0 — so both pads reported
  `02:46:58:00:00:00`, one identity between them. Steam files a PlayStation
  controller under its MAC, which is what the names of its per-controller
  calibration files say, and a pad arriving under a MAC it has already recorded
  is the one that goes missing. So the pad was there and wasn't: the host
  controller's list, the devnode tree and a plain HID app each showed the
  persona attached, enumerating and streaming, while Steam's usable-controllers
  list — and the games behind it — held one Sony pad where the workspace had
  two, which of the pair surviving came down to arrival order. The MAC's tail
  now comes from the persona's own USB serial, already fixed per device id:
  unique per pad, and the same pad keeps the same MAC session after session,
  which is what a host keying controllers by MAC wants. The index parameter
  existed only to make that MAC unique, so it leaves the persona API with the
  collision; the device id was always the identity.

## [0.16.9] - 2026-11-04

### Added

- **Output synced to the display.** Settings → Performance → **Sync to the
  display** reports on the display's frames instead of at a fixed output rate. A game
  reads the mouse once a frame, and at a fixed rate the number of reports landing in
  each frame changes from frame to frame, so a mouse moved by a held stick or gyro
  judders; only a very high rate hid it. Synced, the virtual devices report a set
  number of times a frame (**Reports per frame**: 1, 2, 4 or 8, 4 by default), evenly
  spaced and locked to the frames, so every frame gets the same. **Phase in frame**
  moves the reports within the frame, away from the moment the game reads its input.
  With G-SYNC or FreeSync the display refreshes when the game shows a frame, and
  **Follow variable refresh (VRR)** (on by default) follows the frames as they come;
  off, it reports at the display's maximum rate as if it were fixed. Below the
  display's range, where the driver shows each frame twice, the reports follow that;
  the odd frame shown twice after a frame-rate change is skipped. On Windows it
  follows the display the foreground window is on, in borderless and exclusive
  fullscreen alike. Linux can't tell which window is in front, so there it follows the
  fastest display that's on, by the kernel's own timing of each refresh. The readout
  shows the display, its rate, and whether VRR is at work. Until the
  display's frames arrive, and whenever they stop, output goes at the reports per
  frame times the display's refresh rate. The gamepad settings panel has the same
  rows. **Tune over the game** binds a gamepad shortcut that opens the phase as a
  slider over the game, with a strip showing where in the frame the reports land: the
  left stick or D-pad moves it and East closes it. The game keeps every other input,
  so a gyro or right stick can aim while you tune. The slider shows the display's
  live status too, as a window over a borderless game can turn VRR off on some
  systems.
- **Save as default in the Calibration window.** Beside **Save…** and **Load…**,
  **Save as default** makes this pad's settings the start for every pad of its type
  you add from then on: trigger points, clicks, hysteresis, deadzones, filters and the
  rest. What the pad's own calibration measured off it (gyro and accel offsets, stick
  centres, trigger ranges) stays with that pad and isn't part of the default. Each
  type keeps its own: a DualSense, a Switch Pro and a Steam Controller each have one.
  **Digital triggers → analog** and **Ignore capacitive touch in Learn** are part of a
  pad's calibration now too, so Save, Load and the default carry them.
- **A Steam Controller's two trackpads as a PC trackpad.** With the Virtual Keyboard
  and Mouse's **Gamepad touchpad → trackpad** on, each of its trackpads has a job of
  its own: the right one moves the pointer and pressing it is a left click, the left
  one scrolls both ways and pressing it is a right click, and pressing both is a middle
  click. Other pads work as before, with one touchpad and two-finger gestures.
- **Steam Controller trackpad tracking.** The Calibration window's trackpad settings
  apply to every trackpad report before anything reads it:
  - **Stabilisation** (50% by default) steadies a resting or slowly moving finger, so
    the pointer stops shaking, while a quick swipe still keeps up.
  - **Click force**, for each pad, sets how hard to press it for a click, instead of
    the pad's own click point; it lets go a little under it. **Own**, the pad's own
    click, is the default.
  - **Click stabilisation** (60% by default) holds the pointer still as you press,
    from that share of the click's force until a moment after you ease off, so
    pressing doesn't move it. A move further than a press rolls the thumb lets go
    at once, so a firm swipe or a click-drag still moves. Afterwards the pointer goes
    on from where it was held and catches up with your thumb as it moves, so every
    edge stays in reach. At Own, a pad's click force is learnt from your first clicks.
  - Each trackpad's picture shows how hard you press as a circle around your thumb,
    with rings where it clicks and where the hold starts.
  - **Click feedback** is one set for both pads, or with **Per pad** each pad's own.
- **Steam Controller trackpad press.** Each trackpad's press is an analog input of its
  own, **Pad press L** and **Pad press R** (`touch1_pressure`, `touch2_pressure`):
  0 untouched, 1 at the click (the set click force, or the pad's own click once it
  has clicked), held at 1 past it. A Remapper or Map Action card on a trackpad click
  can take the **Analog** press mode, which passes that press on, so pressing a
  trackpad can pull a trigger gradually. On a pad without a press, a click there
  drives full while held, as any button does. A card on a trackpad click or press
  also gets the **Response curve** with its threshold: with a threshold, a click
  card fires where the press reaches it, click or not. A click reads both ways, as
  a trigger does, so the press is no pick of its own; it's on the pad's node as
  outputs, a saved node gaining them too. In Touch Zones a touch or click card on
  a pad with a press gets the curve and threshold the same way, an Analog card onto
  a trigger takes the press of the finger in its zone (from the threshold, the
  pad's own trigger still counting), and in ports mode each pad has a **Press**
  port beside its Click. Map Action rows get the same Response curve and
  threshold, on any analog input. An Area Mapper on a trackpad has **By press**
  on its cards: the press, through the card's curve, scales the card's analog
  outputs, and with a threshold the cell fires only once pressed that hard.
- **Steam Controller glyphs.** Its mappings show its own buttons: the grips, the
  stick touches, the aux (···) button, View for Select and Menu for Start, its L4,
  L5, R4 and R5 back buttons, and its two trackpads as touchpads marked L and R.
  The rest keep the Xbox glyphs, as its face buttons are lettered the same. In the
  input picker its touchpad section is its two pads, each touched and clicked (the
  right pad's click no longer among the Misc buttons), without a one-pad
  touchpad's zones, and Learn takes a pad's touch or click as that pad's. It also
  has its own picture in the device lists and node headers, and **Steam Controller**
  is a skin of its own in a mapping node's skin menu.
- **Steam Controller trackpad calibration.** The Calibration window's **Grip and
  Touch** section is laid out like the sticks above it: each trackpad drawn as your
  thumb reaches it, with its trail and press, and its grip beside it. Holding the
  controller as you play, trace each pad's edge with your thumb: where it falls short
  of a corner, that direction is stretched out to the edge, so the whole pad is in
  reach. Under each pad, an **Outer deadzone** reads the band inside the edge as the
  edge itself, and **Offset** moves that frame away from the pad's grip, the left
  pad's to the right and the right pad's to the left: a thumb moving toward the grip
  slides off over the pad's edge before it gets there, so that edge comes sooner, and
  the pad's middle moves with it. Both apply wherever the trackpads are read: the
  Virtual Keyboard and Mouse, Touch Zones, the Area Mapper and the rest.
  The grip sensors are strips beside the pads, lit while they sense a hand, with the
  sensor's reach and where it lets go as marks to drag (one setting covers both
  grips, as on the pad). The pad reports only whether a grip senses a hand, not how
  near, so the strips light up to the mark.

### Changed

- **Paddle labels cut out of their glyphs.** The label on a generic paddle glyph
  (PL1, PR2…) is a hole in it now, as on the Steam Controller's own L4 and R5,
  instead of white text with a dark outline. The input picker shows it too.
- **Trigger calibration, buttons first.** In the Calibration window's trigger
  section, **Start** and **Reset** come right after the steps they go with, then the
  digital point, hysteresis and debounce. **Trigger click** goes under the trigger
  arcs when that leaves the section shorter, as in a narrow window, else under the
  rest.
- **A pad taken off a tab keeps its calibration there.** Deselecting a pad, or
  having another pad replace it, used to throw its calibration away, so picking it
  again started over. The tab now keeps what each pad had, by the pad and by its type
  (so a Steam Controller on its cable gets what it had on its dongle), and a pad
  picked again starts from that, then from its type's default, then from stock. It's
  saved with the tab, in the workspace and in a saved patch. Removing a pad's node in
  the Advanced view keeps it too.
- **New stock trigger settings.** The digital trigger's point now sits at 10% of the
  pull, the arc's 10% mark, instead of halfway. A trigger click is 300 Hz for 5 ms
  where the pad can play that (a Steam Controller, a DualSense's haptics), instead of
  170 Hz for 20 ms, and at -5 dB instead of full: a high, short, softer click shakes the
  gyro's aim least. Its release click starts 6 dB softer still. Hysteresis starts at 2%
  instead of 3%, and its slider moves in 0.5% steps. A pad whose node never changed
  these from stock takes the new values; one you've set keeps yours.
- **Steam Controller stock settings.** Its trackpads' click feedback is on from the
  start: the pad's light click, at -7 dB, on press and on release. **Ignore capacitive
  touch in Learn** is on from the start too, so holding the controller, which touches
  its grips and stick caps, can't take a Learn meant for a button.

## [0.16.8] - 2026-11-03

### Added

- **Trigger clicks on every pad.** The Calibration window's **Trigger click** is no
  longer only for a Steam Controller: any pad with haptics or rumble can click as a
  trigger passes its point. Analog triggers (Xbox, DualShock 4, DualSense) get the cyan
  pin beside the yellow one. A pad with digital triggers, like a Switch Pro's ZL / ZR,
  gets a **Trigger Haptics** section and clicks as each trigger is pressed, and so does
  a pad FlexInput knows only through SDL (halfway down, if its triggers are analog).
  HD haptics (a Switch Pro, a DualSense on USB) play the pitch and softness. A Switch
  Pro's pitch reaches from 82 to 1253 Hz, its strength follows its own amplitude scale,
  and its click lasts at least 35 ms, as shorter ones were dropped. Rumble motors play strength and length only,
  50 ms by default so the motor can spin up. Everywhere but a Steam Controller, 0 dB is the
  actuator's full strength, and the click plays on top of the game's rumble. A
  Joy-Con 2 gets none yet, as FlexInput doesn't drive its rumble.
- **Release clicks.** Each trigger's box now has **Press** and **Release** tabs. Tick
  **On release** to click as the trigger comes back past the point, with its own
  strength, pitch, length and softness; it starts 6 dB softer than the press. On a
  DualSense the default adaptive-trigger effect moves to an **Effect** tab beside them.
  A Steam Controller plays release clicks too. The press has a tick box of its own on
  each side, so one trigger can click and the other not, or click only on release.
- **Trigger hysteresis and debounce.** A **Hysteresis** slider under the trigger arcs
  sets a band around the digital trigger's point and the click's, shown faint on the
  arc in each pin's colour, as a share of the trigger's full travel, so a narrower
  range doesn't narrow it. A pull from rest presses right at the point. Once down, a
  trigger lets go under the band's bottom, and if it hasn't gone back to rest, presses
  again only past its top, so an unsteady pull at either point doesn't flicker it. Near
  either end the band shifts to stay its full width inside the travel. **Debounce**
  (4 ms at least, by default) is how long a trigger stays under the band before it lets
  go, so a dip shorter than that is jitter. Where the band reaches rest, nothing under
  the point guards it, so there a press waits the debounce off rest too, and a trigger
  barely pressed, blipping on and off rest, stays quiet; elsewhere the press is
  instant. Both apply to the digital trigger (with **Digital triggers** on) and to the
  click alike, 3% and 4 ms by default; the digital trigger had neither before. A click
  point can now sit right at rest, pressing on any movement off it; it used to be kept
  1% up the range.
- **Audio Stream Haptics: Split L/R and Pure tones.** A new **Bands** row has two
  options. **Split L/R** gives each side one band as its own tone, the low band on the
  left and the high band on the right (**Swap** trades them), so a pad that plays one
  pitch per side plays two. **Pure tones** stops the bands modulating each other, so
  each plays clean, whatever **Balance** is set to.

### Changed

- **A clearer, larger trigger arc in the Calibration window.** It's one thick track
  showing the trigger's raw travel, on a scale that gives the first 10% of travel
  half the arc, where a light pull and the deadzones need the room. The range's ends
  are orange flags on its inner side. The yellow digital pin and the cyan click pin
  sit outside it, each with a line of its colour across it. The fill tells you where
  the trigger is: red where the range throws travel away, green inside it, yellow
  past the digital point, cyan past the click, and both side by side past the two.
  The click's strength, pitch, length and softness are now faders like the adaptive
  effect's numbers, in a narrower column that leaves the arc more room.
- **The pins stay put when the range changes.** Moving a range flag, recalibrating or
  resetting the range used to squeeze the yellow and cyan pins along with it. Now each
  pin keeps its distance from the end it sits nearer: that end takes it along, and the
  other end pushes it only once it reaches it.
- **The Calibration window resizes both ways and scrolls.** It used to resize in
  width only, its height following its sections, so a wide window ran off the
  bottom of the screen. Now its height is yours to set too, down to a minimum, and
  the body scrolls when the sections are taller than the window.
- **A DualSense on Bluetooth plays HD haptics on its motors.** Bluetooth gives it no
  audio for its HD actuators, so anything driving those pins (Audio Stream Haptics, a
  game's haptics through a virtual DualSense, a trigger click) was silent there. It now
  plays on the rumble the pad emulates on the same actuators, without the pitch.

### Fixed

- **The Steam Controller no longer drops out for seconds.** FlexInput now reads it
  straight off its own reports instead of through SDL. SDL's driver sent the controller
  a setting every 3 s from inside the update that reads every SDL pad, and waited for
  the answer with no time limit; the puck sometimes held one for seconds, and the
  controller, with every other pad, froze that long. The settings now go out from a
  thread of their own, where a slow answer stops nothing. Wiring, calibration and
  haptics carry over: same device, same pins, same values. FlexInput also turns the
  controller's IMU back on whenever it stops, as it can after Steam Input takes the
  pad and lets it go.
- **A slow SDL update no longer freezes every other pad.** SDL now runs on a thread
  of its own. It looks for pads again after any device change on the PC, at startup
  most of all, and that could hold FlexInput's whole input loop for most of a second.
  Now only the pads SDL reads wait, with their motion stopped meanwhile.
- **A trigger click at the very bottom of its trigger clicks every pull.** Placed at
  the start of the range, it never let go once the trigger had passed it, so it
  clicked once at most: it now lets go as the trigger comes back to rest. Dragged
  onto the yellow pin, the cyan pin now snaps to exactly the same point. The
  Calibration window also says when the yellow pin doesn't decide the pad's digital
  button: that takes **Digital triggers** on in the pad's node.
- **A Switch Pro plays every pitch its HD rumble can.** Since Audio Stream Haptics
  arrived, every frequency on its HD rumble pins was squeezed into 82–164 Hz, the
  bottom octave. The pins now span the pad's whole frequency table, 82–1253 Hz (320 Hz
  at 0.5). Up to 626 Hz the pitch plays on both of the pad's bands, as before. Above
  that, where the low band stops, it plays on the high band alone. FlexInput used to
  send an empty low band there, which the pad refused: at a frequency of 1 it held
  whatever it was playing. Rumble that FlexInput gives a pitch itself, such as a
  game's classic rumble or the ping, keeps the 123 Hz it has played at. Audio Stream
  Haptics on a Switch Pro now spreads its pitches over the wider range too.
- **A short rumble burst over the Bluetooth dongle is no longer lost.** The dongle
  writes a Switch Pro's rumble no closer than 12 ms apart. A burst that started and
  ended between two writes never went out at all; now it goes out on the next write.

## [0.16.7] - 2026-11-01

### Added

- **Bind a turn by a set angle to any button.** Tick **Map flicks here** in an RWS Aim's
  header, and Remapper, Touch Zones, Lean, Virtual Menu and Area Mapper cards can output a
  flick: pick **Mouse flick** on the picker's Keyboard & Mouse tab, or **Flick** beside
  the right stick on its Gamepad tab. Each press turns once, however long it's held.
  Select it in the output list to set its angle (45° steps, or single degrees on fine:
  West on the pad, dragging or typing with the mouse; right is positive) and how long
  it takes (LT + Up / Down on the pad; by default the module's flick Smooth time). It
  goes through the module's Scale but not RWS, and a stick flick can't turn faster than
  the module's Stick °/s. The output cells only appear while a module on the tab is the
  target. If more than one is ticked, each of them turns every flick. In a JSM config,
  bind it by name: `FLICK_R90`, `FLICK_L45`, or with its own time `FLICK_R180_120MS`.
  It goes where `FLICK_STICK_OUTPUT` says.
- **Has Changed can ignore small movements.** Its new **Hysteresis** setting keeps
  it quiet until the input has moved that far from where it last reacted, so noise
  and a shaky hand don't set it off, while a slow drift still does once it has gone
  far enough. It reads as a percentage, or in °/s or G when the input is a gyro or
  accelerometer. At 0, the default, every change counts as before. With Hysteresis
  on, a signal that keeps moving makes it fire in pulses rather than stay on.
- **Touch sensors level on the 3D viewer.** A new **Touch sensors** slider sets how
  brightly a touched capacitive sensor lights: the stick caps and grips of a Steam
  Controller. Grips now start as dim as the caps. At 0 neither is shown; a stick click
  still lights its cap fully.
- **Sample and Hold module.** Holds any type of signal and outputs it as that same
  type. In **Sample** mode, each 0→1 on its Trigger pin samples the input, and the
  output holds that value until the next one. In **Hold** mode, the output follows the
  input and freezes for as long as its Gate pin is 1.
- **Steam Controller clicks have a tone, a length and a softness.** Each trigger's
  click in the Calibration window now has a pitch, a length and a **soft** amount
  beside its strength. At 0% soft a click starts and stops dead; higher, more of it
  fades in and out. A trackpad's **Click feedback** gains **Tone** beside its Light
  and Strong clicks, with the same three settings, and so does an Area Mapper cell's
  **Haptic**. The Calibration window's Grip and Touch section is now in two columns.
- **Remapper presets.** Two icons in the Remapper's top-right corner save its cards
  to a `.fxremap` file and load one back, replacing the cards it has. They sit in the
  module itself, so a pinned Remapper widget has them too.
- **Edit a mapping card's input or output.** Click a card's row to open the picker on
  that side, holding what the card has now. A Remapper card has both (West switches
  sides); a Map Action card its input; a Lean, Touch Zones, Virtual Menu or Area Mapper
  card its outputs, since the lean or the zone is its trigger. With a pad, inside the
  list, Select opens a card's input and Start its outputs (from the action row, the new
  card being drafted). Every card list's cards now move by a grip on their right edge.
- **Reorder mapping cards with a pad.** Hold South on a card in any of those lists to
  pick it up, then move it with up and down; a zone's card moves among that zone's
  cards. East puts it down; South puts it down and opens it for editing. A quick press
  of South still opens the card.

- **Wiring by touch.** Pins now take a touch well off their shape, and a wire let go
  near a pin lands on the nearest one that accepts it. Hold a pin that has wires for a
  second, until the ring around it fills, to pick them all up and move them; they stay
  connected where they were until they land. Letting a wire go on empty space opens a
  menu: **Cancel**, **Delete wires** (when moving existing wires) and **Add module**,
  which connects every wire you're carrying to the new module.
- **Easy mode scrolls by touch.** Drag a finger over the layout to scroll it. A finger
  that lands on a list that can scroll, like a pinned Remapper, scrolls only that list,
  even at its end, and a second finger elsewhere can scroll the layout at the
  same time. Controls you can drag, like sliders, still take the drag.
- **Hold a wire for its menu, by touch.** Hold a finger on a wire for a second, until the
  ring fills, for the same menu a right click gives: delete it, or insert a module on it.
  The nearest wire within reach gets thicker as soon as the finger lands, and stays
  thick while its menu is open. Moving off pans the canvas as usual.
- **Bend a curve with a second finger.** While a finger holds a point in a Response Curve,
  Vector Response Curve, Two-Way Response Curve, Envelope or Vector Reshape graph, the
  bend handles that used to need Alt appear, and another finger can drag them. The canvas
  doesn't pinch-zoom meanwhile. Holding a point still for most of a second deletes it, as
  before, unless another finger is down. A red ring fills around it first: move your
  finger before it closes to keep the point.
- **Bigger menus for touch.** Right-click-style menus and the File menu get finger-sized
  rows when opened by touch, on Windows and Linux. A menu too long for the screen scrolls,
  with a scroll bar that stays visible to show there's more. Dropdown lists keep their
  size for now.

### Changed

- **Curves and scopes keep track of a signal's source through more modules.** A
  Response Curve or Oscilloscope fed by a gyro or accelerometer now reads in °/s or G
  even if the signal went through Multiply, other math, Delay, Average, DC Filter,
  Sample and Hold, Selector, Split or the Vec / Axis converters on the way. A scope's
  legend names the source and what last shaped it, such as "Gyro X (roll) · Multiply".
  As with a directly wired gyro, such a curve now works on the sensor's whole range,
  and In / Out only zoom its graph. A curve that used In / Out to rescale a gyro after a
  Multiply will respond differently, so set that scale on the Multiply instead. The
  **Gyro Response Curve** in the General Purpose presets now reads in °/s and zooms to
  ±500 °/s, and responds exactly as before.
- **A gyro curve driving a stick reads its output in %.** When a Response Curve's input
  is a gyro or accelerometer and its output ends on a stick or trigger, its In axis
  stays in °/s or G while its Out axis shows that range in %. Out zooms on its own and
  is no longer linked to In. A curve feeding RWS Aim or a gyro pin keeps the sensor's
  units on both axes.
- **RWS Aim and the config overlay find a stick behind a Multiply whatever its pin
  order.** A Knob on the Multiply's first pin no longer ends the search, so flick
  stick detection works there, and the overlay passes only the pins in use rather than
  the whole device.
- **The Panic button now engages Panic mode.** It reads **OFF (Ctrl+~)** or **ON (Ctrl+~)**,
  with your shortcut, and a click or tap toggles it. **Ctrl+click** re-binds the shortcut,
  which is what a plain click used to do.
- **The mouse wheel over a list in Easy mode scrolls only the list,** when it has somewhere
  to scroll. It used to scroll the layout along with it.
- **The wire menu's categories open on hover,** like every other menu's.
- **Ctrl+drag moves wires only when they land.** Wires used to leave their pin as the
  drag began, so giving up on it lost them. They now stay until they land somewhere, and
  dropping them on empty space offers **Delete wires** in the same menu touch gets. The
  menu for a wire dropped on empty space now starts with **Cancel**.

### Fixed

- **A touch on Windows no longer counts twice.** Windows also sends each touch as mouse
  input, and turns a finger held still into a right click when it lifts, which on a pin
  could delete its wires. A pen still works as before.
- **Menus opened by touch stay open.** The canvas's Add module menu closed as soon as the
  finger lifted, and letting a wire go on empty space showed nothing at all.
- **Pinching over a module zooms and pans without moving the module.** A finger on a
  module used to drag it along with the gesture. Two fingers now move the view wherever
  they land on the canvas, on a module's frame or a pin too. A finger on a control in a
  module, like a slider, keeps it, and the canvas stays put. No menu opens from a finger
  resting during a pinch.
- **A held pin no longer goes dead.** Keeping a finger on a pin for most of a second
  before dragging stopped the wire from coming out at all.

## [0.16.6] - 2026-10-31

### Added

- **Steam Controller (2026) haptics.** The pad's node now has inputs for all four
  actuators: each grip motor, with two carriers like a DualSense's haptics, so an
  Audio Stream Haptics patch drives it unchanged, and each trackpad, with an
  amplitude, a frequency and a click. Rumble stays as it was.
- **Trigger click for the Steam Controller (2026).** In the Calibration window,
  turn on **Trigger click** and drag the cyan pin to where each trigger should
  click. The pin keeps its distance from the yellow digital pin when you move that
  one, and each trigger has its own strength. While it is on, the pad's own
  full-pull point is out of reach, so Steam's click at the end of the pull stays
  quiet, and so does anything bound to Full Pull in Steam Input.
- **Grip and Touch settings for the Steam Controller (2026).** The Calibration
  window has **Sensor range** and **Hysteresis**, the same two settings as Steam's
  Grip Sensors page, with a live light for each grip. Under **Trackpads**, **Click
  feedback** plays a click as you press a pad, optionally on release too, with a
  strong option and a strength.
- **The Steam Controller's pad clicks and sensors go by their names.** The pad
  clicks read **Pad click L/R**, Misc 3/4 **Cap sens L/R** and Misc 5/6 **Grip sens
  L/R**, in the picker, on cards and on the pad's node, and its 3D model lights a
  stick cap dimly while your thumb is on it.
- **Feedback Control can drive the Steam Controller's trackpads.** It has inlets
  for each pad's amplitude, frequency and click, and a click for each grip, added
  to the end of the list so saved nodes keep their wires. Its HD Rumble inlets drive
  the grip motors.
- **Area Mapper: touchpads and haptics.** On a Steam Controller the Input list reads
  **Touchpad L** and **Touchpad R**. A cell can now give a **Haptic** as the point
  crosses its border, with its own strength, and **All cells in layer** gives the
  whole layer that cell's setting. It plays on the trackpad for a touchpad input and
  on that side's grip motor for a stick, or as a short rumble on a pad without them.
- **Calibration sections fold away.** Each has a chevron on its heading, and the
  window's height now follows what's open. A section stays open while its capture
  is running.

### Changed

- **"Suppress capacitive touch" is now "Ignore capacitive touch in Learn", and
  that is all it does.** It used to mute the sensors everywhere, so a stick cap or
  grip mapped to something did nothing with it on. Now only Learn ignores them:
  choose one from the picker and it works, with the toggle left on.
- **Gyro stays accurate at low polling rates.** A pad reporting faster than it's
  polled used to lose every motion sample but the newest, and the rotation with
  them. All of them now count, as their average. This applies to pads read through
  SDL and raw HID; sticks still read their newest position, which has no such loss.
- **A button tap shorter than a poll is no longer missed.** It now reads as pressed
  for that poll.
- **A changing lightbar colour is sent about 30 times a second at most,** where a
  game animating it could take a report every output pass. Rumble and triggers
  aren't affected. A pad on SDL also no longer shows half-updated colours in
  passing, as each colour now goes out whole.

### Fixed

- **HidHide now hides a Steam Controller from Steam.** The pad has several HID
  collections, and on a puck a set for every pad slot, but only the first found was
  hidden, often an empty slot's, which left the pad itself open. All the ones a
  program can read it through are hidden now, including any other pad on the same
  puck. Restart Steam or replug the puck once, since a program that already has the
  pad open keeps it.
- **The Calibration window now shows trigger settings for the Steam Controller
  (2026).** It treated the pad as having digital triggers, so its analog range and
  digital threshold could not be set.

## [0.16.5] - 2026-10-30

### Added

- **Click-jolt filter for gyro.** On pads whose microswitches sit on the same
  board as the motion sensor, every click knocks the sensor, and the gyro reads
  it as a sharp flick. In the Calibration window, turn on **Click-jolt filter**
  and open **buttons…**, then press each button a few times to see how big and
  how long each one's jolt is. Buttons that jolt the gyro tick themselves, with
  the time they need, unless you turn off **Apply measurements automatically**,
  and you can tick or adjust any of them by hand. The gyro and accelerometer then
  hold their value through the jolt of those buttons' presses and releases, then
  slope back to the live signal over the **Release** time, and nothing else is
  touched or delayed. If a pad reports the jolt before the click, the window says
  so and offers **Look-ahead** of up to 5 ms, which catches that part too at the
  cost of delaying the motion by that much. A small graph on each button's row
  shows its last click: the gyro in red and, on ticked buttons, what the filter
  leaves of it in blue. Change a time and blue redraws on that same click, so you
  can see how much hold and release it needs. Hover a graph to enlarge it.
- **Save and load calibration.** The Calibration window's title bar now has
  **Save…** and **Load…**, which keep all of its settings in a `.fxcal` file: gyro,
  orientation, stick and trigger calibration, deadzones and filters. Use them to
  apply the same settings on another patch or PC, or when a pad connects through
  another dongle or channel. Loading replaces all of that pad's calibration
  settings, including any the file doesn't have, which go back to their defaults.

- **Lower processing rates.** The processing sample rate can now go down to the
  polling rate, as low as 125 Hz, and can follow the output rate instead: **Same
  as output** uses the least CPU, **2x output** costs twice that and makes timers,
  gestures and PWM twice as fine. Set by hand stays the default, and your rate is
  unchanged. On the patches we measured, even 1x barely changed the output.
- **Freeze and dim unused windows.** A new option beside Background repaint rate
  in Settings, off by default. FlexInput windows without focus stop drawing and
  stay dimmed on their last frame, including when another FlexInput window has
  focus. Mappings and overlays keep running. Your first click on a dimmed main window
  works straight away, and passing the pointer over it costs nothing. A sub-patch
  editor wakes when the pointer moves over it. A pinned or see-through window
  stays live.

### Changed

- **Mappings use about half the CPU.** The engine no longer looks up and copies
  every pin by name on every tick, which was most of its work, so a patch runs
  about twice as fast with exactly the same outputs. Nothing to set up, and nothing
  is locked: every edit still applies at once.
- **Easy mode draws faster.** Every frame re-read and re-hashed all presets and
  serialized the whole sub-patch to JSON, about a third of a frame even without a
  presets folder. A new or edited preset now shows up within 2 seconds.
- **A minimized FlexInput uses less CPU.** Minimized windows no longer draw
  anything. Mappings, overlays and shortcuts carry on as before. On Linux this
  needs a desktop that reports minimized windows, which Wayland doesn't; the new
  option below covers it there, since a minimized window has no focus.
- **Tidier gyro section in the Calibration window.** **Axis alignment** is now
  folded away under a chevron, and says "applied" when an alignment is in
  effect. Its Roll, Pitch and Yaw buttons fit on one line, with the movement for
  each in a tooltip.
- **The spike filter is now off by default.** Now that it works everywhere (see
  below), it delays the gyro by at least one report, so only a pad with spikes
  should pay for it. Calibrating turns it on when it finds spikes, with the least
  setting that removes them, and leaves it alone when it finds none. A pad you
  have already changed its settings on keeps them.

### Fixed

- **Average's window is now set in milliseconds.** It counted processing ticks,
  so the same patch averaged over a different length of time at every sample
  rate. Existing patches load with the length they had at the default 2000 Hz: a
  window of 10 becomes 5 ms. If you run a different sample rate, your window was
  already a different length of time and now becomes that one, so check it.

- **The spike filter now works on SDL and Joy-Con 2 pads.** It counted polls
  rather than reports from the pad, so once polling ran a few times faster than
  the pad reports, spikes went straight through at every setting. Its window now
  counts real reports whatever the polling rate. On these pads it now really
  does delay the gyro while on: by one report at window 3 (1 ms at 1000 Hz, 4 ms
  at 250 Hz) and more at wider windows, so check your window if you raised it
  while it wasn't doing anything. The spike check in calibration tunes from real
  reports too.

- **Gyro aim on the virtual DualSense and DualShock 4 no longer goes
  diagonal.** The virtual pad reported its tilt on the wrong axes, forward
  and sideways swapped, and its roll reversed. A game that aims relative to
  gravity (player or world space gyro) then read a pad held nose-up as
  tipped to one side, so raising a pad held at an angle moved the aim
  diagonally. The virtual DualSense Edge and the Audio & Haptics DualSense
  had the same fault. They now send motion as a real pad in the same pose
  would. Local-space gyro only had its roll reversed.

## [0.16.4] - 2026-10-29

### Added

- **Audio & Haptics on Linux.** As on Windows, the virtual DualSense and
  DualSense Edge can now come with their USB audio on Linux: a speaker and
  haptics output and a microphone, so games that author HD haptics stream
  them to FlexInput. Linux sees them as real wired pads, attached through
  the kernel's USB/IP host controller. The first time, Linux asks for your
  password once to set that up.

- **HD haptics on a wired DualSense on Linux.** FlexInput now plays HD
  haptics on a DualSense connected by USB on Linux, as it does on Windows:
  the HD haptics outputs, Audio Stream Haptics, or a game's haptics passed
  on from the virtual pad. They play on the pad's own sound card, so while
  they do, no other program can play sound to the pad.

- **A Bluetooth dongle for FlexInput on Linux.** FlexInput's own Bluetooth,
  which Joy-Con 2 and Bluetooth Classic controllers connect through, can now
  run on a USB adapter on Linux too. Hand one over in the Bluetooth window
  ("Use with FlexInput", one password prompt).
  While FlexInput runs it takes that adapter from Linux's own Bluetooth, so
  a second adapter is best; "Give back to Linux" returns it at once.

- **No more Zadig on Windows.** The Bluetooth window hands an adapter to
  FlexInput on Windows too: "Use with FlexInput" installs Windows' own
  WinUSB driver on it, as Zadig did, after one Windows permission prompt.
  "Give back to Windows" removes it again, from an adapter Zadig set up as
  well.

- **The Bluetooth window lists every adapter.** It shows which one the
  system's own Bluetooth uses (Windows runs one at a time; Linux all of
  them, with a default), including one whose Windows driver couldn't start
  because another adapter already runs, and warns before handing over an adapter that
  likely won't find controllers, such as a laptop's built-in one or an Intel
  or MediaTek adapter, whose firmware FlexInput can't load.
- **Any Bluetooth Classic controller over FlexInput's own adapter.** Pairing
  asks each controller what it is. FlexInput reads Switch Pro controllers
  itself, and on Windows Xbox controllers (and pads in their Xbox mode),
  DualShock 4 and DualSense controllers too (the Edge included), with
  motion, touchpad, rumble, lightbar and adaptive triggers where they have
  them.
  Every other controller goes to the system with its own report layout, so
  its driver, games and FlexInput read it as usual: on Linux the way Linux's
  own Bluetooth would, on Windows as a USB controller through usbip-win2,
  which handing an adapter over now installs under the same permission
  prompt (the Bluetooth window offers it for adapters handed over before).
  Controllers that pair the old way, with a PIN, pair too.
- **Pairing keeps looking.** "Pair new controller" searches until a
  controller pairs, you cancel, or the Bluetooth window closes, and controllers
  already connected keep working while it does.
- **Linux: Bluetooth DualSense motion.** FlexInput's own DualSense reader
  refused the controller's Bluetooth reports by one byte, so motion and the
  touchpad didn't come through it on Linux.

### Fixed

- **Pinned widgets in sub-patch layouts find their controller.** In Easy
  mode and on a sub-patch's layout, a pinned JSM Config sensitivity curve
  (or the pinned editor) showed no live gyro dot, and a pinned Input Viewer
  showed no device: they couldn't follow the sub-patch's input back to the
  controller. They now do, as they already did on the config overlay.

## [0.16.3] - 2026-10-28

### Added

- **Gamepad window switcher on Linux.** Holding Select / minus opens the
  desktop's Alt+Tab switcher, as on Windows: right-stick flicks move the
  selection and releasing the button switches. It needs a desktop that binds
  Alt+Tab (KDE Plasma and GNOME do; Hyprland and Sway don't by default).

- **FlexInput's icon on Linux.** Wayland takes a window's icon from the app's
  desktop entry, so FlexInput now writes one, with its icon, to
  `~/.local/share` when it starts. FlexInput also shows up in the application
  menu.

- **Hiding controllers FlexInput reads through SDL on Linux.** Third-party
  pads and the other controllers FlexInput reads through SDL couldn't be
  hidden on Linux, so games saw them next to the virtual pad. They're now
  hidden like any other remapped controller. Joy-Con 2 still can't be.

### Changed

- **Overlays sit above everything on most Linux desktops.** On desktops with
  Wayland's layer shell (KDE Plasma, Hyprland, Sway and most others) the
  overlays, and the pickers that open over a game, now sit in the desktop's
  top layer: above every window, a fullscreen game included, never tiled and
  never in the taskbar or Alt+Tab. They leave the keyboard with the game,
  taking it only while you type into one or arrange one in edit mode.

- **The config overlay lets clicks through on Linux.** As on Windows, it
  takes the mouse only over its pins and toolbar, and clicks anywhere else
  reach the game; on Linux it used to cover the whole screen. The same goes
  for the info overlay in edit mode.

- **FlexInput runs as an X11 app on GNOME.** GNOME has no layer shell, so
  FlexInput runs there under XWayland, where GNOME keeps the overlays and
  pickers above a fullscreen game and out of the dash and Alt+Tab. At a
  fractional display scale (125%, 150%) FlexInput looks slightly soft there.

- **SDL updated to 3.4.18.** The bundled SDL, which runs the controllers
  FlexInput doesn't read natively (Steam Controller, 8BitDo and other
  third-party pads), was four releases behind at 3.4.10.

- **A newer controller database.** A controller SDL has no built-in mapping
  for starts Learn from its SDL_GameControllerDB layout. That database is now
  upstream's copy of 2026-10-27 instead of the older one gilrs ships, with
  layouts for 59 more Windows controllers.

### Fixed

- **"Route all pads through SDL" no longer loses hidden controllers on
  Linux.** With the switch on, a controller FlexInput was hiding disappeared
  from FlexInput too: SDL couldn't open it, and FlexInput kept it hidden
  because it seemed to be missing. SDL now reads hidden controllers the way
  the rest of FlexInput does.

- **Hidden controllers stay hidden on Linux.** Cutting Steam off from a
  hidden controller reconnects it, and FlexInput briefly took the
  reconnecting controller off its hide list, so Steam got it back. Hiding
  now holds through the reconnect. It also works on NixOS, where the helper
  couldn't find the system tools it uses.

- **The DualSense lightbar no longer blinks on Linux.** FlexInput rewrote the
  lightbar every second, fading it out, even when nothing in FlexInput had
  set it. It now writes only the LEDs FlexInput sets, and fades out the
  connect animation once per connection. Same for the DualShock 4 lightbar.

- **Switch Pro Controller setup on Linux.** The kernel's own driver sets the
  controller up on Linux, so FlexInput no longer repeats that over it and
  only reads the stick calibration.

- **Gamepad editing of a Remapper pinned to the config overlay.** With the
  same Remapper also showing in the main window, entering it from the config
  overlay scrolled its cards to the bottom and left gamepad navigation stuck.
  The same could happen to Touch Zones and the other card lists.

- **RWS calibration's screenshot reference on Linux.** The 360° reference
  frame had no screenshot on Linux. On KDE Plasma it now captures the game
  through KWin; other Linux desktops still go without.

## [0.16.2] - 2026-10-28

### Added

- **Linux builds.** FlexInput now runs on Linux; it's tested on Bazzite (KDE
  Plasma on Wayland). The app, controllers, gamepad navigation and the
  overlays work. Settings and the workspace live in `~/.config/FlexInput`.
  Symbols and non-Latin text use the desktop's own fallback fonts. Keyboard
  shortcuts work while FlexInput's window is focused; system-wide shortcuts
  aren't there on Linux yet.

- **Virtual controllers on Linux.** Virtual Xbox 360, DualShock 4, DualSense,
  DualSense Edge and Keyboard & Mouse (with media keys) work on Linux under
  the same device names as on Windows, so a patch moves between the two
  unchanged. The Xbox 360 pad looks exactly like a wired one to SDL, Steam
  and Wine; the Sony pads are driven by the kernel's own PlayStation driver,
  so games get their motion sensors and touchpad. Rumble, the lightbar, the
  player and mic LEDs and adaptive triggers that games send come back as on
  Windows. The first virtual device asks for your password once, to allow
  FlexInput to create virtual devices. The DualSense with USB audio is
  Windows-only.

- **Hiding controllers on Linux.** Settings → Hide controllers and the eye
  button on each device card work as on Windows, through FlexInput's own
  helper instead of HidHide: it asks for your password once per session,
  then takes the controllers you remap away from every other program, so
  games and Steam see only the virtual pad while FlexInput keeps reading the
  original. A program that already had the controller open (Steam always
  does) is cut off by reconnecting the controller once; a controller that
  drops out and reconnects comes back already hidden. Everything is visible
  again when FlexInput closes, even after a crash. Xbox controllers can be
  hidden on Linux too; controllers FlexInput reads through SDL, and Joy-Con 2,
  can't. There's no "keep hidden after exit" on Linux.

- **Overlays and Pin stay on top on KDE Plasma.** Wayland ignores
  always-on-top, so FlexInput asks KDE's window manager to keep its overlays
  and the pinned main window above other windows. They don't cover a game
  that's fullscreen and focused.

- **Where the CPU goes, by thread (Linux).** Settings → Performance lists
  FlexInput's threads with their share of a core and their priority.

- **Controller input ahead of a busy desktop on Linux.** The I/O and engine
  threads ask the system for a higher priority, as they run above the UI on
  Windows, so a busy browser or a slow frame doesn't hold up virtual output.

### Changed

- **Pin brings a minimized FlexInput back, and unpin minimizes it again.**
  Pinning FlexInput while it's minimized (from a shortcut, say) restores and
  focuses it; unpinning returns it to minimized.

- **The performance readout suggests a sample rate.** When the engine can't
  keep up at the processing sample rate, Settings → Performance now names a
  rate this machine sustains.

## [0.16.0] - 2026-10-23

### Added

- **Live performance readout.** Settings → Performance now shows what the
  polling and sample rates actually achieve: the I/O loop's measured rate, how
  many reports the virtual mouse is sending, and the engine's ticks and passes
  per second (amber when it can't keep up at the rate set). Expand **Where the
  I/O loop's time goes** for each part of a polling pass — every input backend
  and every virtual device — with its average and worst time over the last
  second. If the polling rate falls short on your machine, a screenshot of that
  table shows why.

- **Output rate, separate from the polling rate.** Settings → Performance →
  **Output rate** sets how fast the virtual gamepads and the virtual mouse
  report to games, on its own schedule. Below the polling rate it saves work
  (or suits an old game that misbehaves with a fast mouse); above it, virtual
  output moves in finer steps than your controllers report — a held gyro or
  stick moves the mouse in smaller, more frequent steps — for less CPU than
  raising the polling rate as high, since controllers aren't read any more
  often. The default, **Same as polling**, works as before. Output from the
  patch can't change faster than the processing sample rate; the setting says
  so when it's set higher. The readout now shows the polling and output rates
  separately.

- **2000 Hz polling and output.** Both rates go up to 2000 Hz (0.5 ms), for
  those who want it. CPU use rises with the rate.

- **Oscilloscope: units, labelled guides, statistics.** Each channel now reads
  in what its wire carries — °/s for a gyro, G for an accelerometer, through
  curves, the 3DOF module and sub-patches — and the Scale field is set in that
  unit. A gyro and an accelerometer on one scope get an axis each, left and
  right, and each keeps its own scale (with Auto, each fits its own channels);
  the unit button beside Scale picks which one is on the left and in the Scale
  field. Guides sit on round values
  and are labelled, with times along the bottom; a new row sets the time and
  value divisions (**Grid H** / **V**), minor guides between them (**Sub**),
  and turns on **Labels**, **Stats** (per channel: now, min, max, mean — a DC
  offset — and σ, the noise; a table whose columns never move, refreshed four
  times a second) and **Peaks** (dashed lines at each channel's min and max).
  Hover over the plot for the time and every channel's value at that point,
  and **Freeze** holds what is shown, with a scrollbar under the plot to go
  back through it. Long windows keep one-sample spikes at their full height
  instead of averaging them away. The plot is as wide as its controls and
  taller to start with, and sized by its corner grip. The new row can be
  pinned and reached with a controller like the existing one. The **Trigger
  Scope** gets all of it except Freeze, with its times counted from the
  trigger — and a scrollbar of its own: each capture now starts with what led
  up to the trigger (up to the history an Oscilloscope keeps), so you can
  scroll back before it, the trigger marked on the plot and on the bar.

- **Save the gyro scope as a picture.** The Calibration window's gyro scope
  has a **Save image** button beside its time window. It saves that window at
  full detail: time runs down the picture at about two pixels per sample, as
  tall as that takes, with every sample marked, value and time guides
  sub-divided and labelled (the value labels repeat down the picture), and
  the scale fitted to the bulk of the samples so noise and offsets stay
  readable — a spike past it is pinned to the edge with its value.

### Changed

- **Virtual controllers run on HIDMaestro 2.0.1.** The driver behind the
  virtual DualSense, DualShock 4, Xbox 360, keyboard and mouse moves from 1.7.3
  to 2.0.1, which its author recommends for FlexInput. Starting FlexInput once
  updates it, which recreates the virtual devices that are up at the time. 2.0
  moved the Sony pads' calibration, pairing and firmware replies, and the Xbox
  360's XInput answers, out of the driver: FlexInput now supplies them itself,
  compiled from HIDMaestro's own device data, so the pads answer exactly as
  before.

### Fixed

- **Gyro calibration centres every axis.** All three calibrations — the
  Calibration window, auto-calibrate, and Calibrate Gyro — rounded any offset
  under about 0.12 °/s to zero, which left exactly that much DC offset on a
  pad whose bias was small: visible on a zoomed-in scope, and slow drift in a
  game. Offsets are now kept as measured. The Calibration window also
  averaged each axis by the first axis's sample count, slightly off whenever
  an outlier was dropped from one axis only. And when a calibration is
  followed by the spike check, the offset is measured again from the last
  three seconds of it, after anything still settling has settled — a Joy-Con
  2 still learning its own bias, or an IMU cooling after the hands.

- **FlexInput and other programs that use HIDMaestro run side by side.** With
  another HIDMaestro program installed (PadForge, say), FlexInput replaced that
  program's newer driver with its own at every start, and with "Keep virtual
  controllers alive" off it removed every HIDMaestro device on the machine,
  that program's included. Now a newer driver, or the same one signed by
  another program, stays; an older one is only replaced at a start when no
  other program is using it; and FlexInput only cleans up its own devices.
  FlexInput also registers its virtual devices the way HIDMaestro 2.0 programs
  do, so starting one of them no longer removes FlexInput's virtual keyboard
  and mouse, and the two never end up driving the same virtual device.

- **Another program's virtual controllers are no longer read as physical
  ones.** A virtual pad made by another HIDMaestro program showed up as a real
  controller, and FlexInput read it as input. If that program mapped
  FlexInput's own virtual pad onto it, the two fed each other, and gamepad
  navigation drifted on its own. FlexInput now ignores those pads.

- **The virtual DualSense's lightbar and LEDs hold when a game reads the pad's
  settings.** Each feature report a game read passed an empty report to the
  feedback decoder, which could reset the decoded lightbar and player LEDs.

- **The polling rate is actually reached.** The I/O loop waited a full period
  after every wake-up, and every wake-up comes slightly late, so each pass lost
  that lateness: 500 Hz ran at about 430 and 1000 Hz at about 780. It now keeps
  to the rate set. The SendInput virtual mouse's 1 kHz thread had the same flaw
  and ran at 650–800 Hz; it now runs at 1 kHz.

- **An Xbox pad no longer caps the polling rate at about 380 Hz.** Whenever
  any XInput pad was present — FlexInput's own virtual Xbox 360 included, from
  any open tab — every polling pass asked Windows about all four XInput slots,
  and asking about an empty slot takes about 0.9 ms. Three empty slots cost
  2.6 ms a pass, which held a 1000 Hz setting to about 380 Hz and the virtual
  mouse to about 330 reports a second, whatever controller drove it. Empty
  slots are now checked only at startup and when a controller connects, and
  Easy mode's player-slot circles no longer poll them either.

- **The gamepad settings panel can change the polling rate.** Its nudge moved
  the rate 50 Hz and snapped it to the nearest valid rate — straight back to
  where it was. Polling rate and the new output rate step through their valid
  rates instead.

## [0.15.9] - 2026-10-15

### Added

- **Unknown controllers: Learn their layout.** A DirectInput pad, wheel or
  stick that no controller database knows used to show up with its buttons
  scrambled. It now appears as its own device, and its node has a **Learn**
  button: press a button or move a stick, trigger or D-pad, and pick what it
  is from **Assign to…**. Learn says what it saw — a button, a centred axis,
  an axis resting at one end like a trigger, or a hat — and offers the
  matching Auto-Map pins, worded by the way you pushed ("Left Stick — you
  pushed it up") so a stick never comes out inverted. Two triggers sharing one
  axis, a D-pad reported as two axes, and triggers that click before their
  travel all map properly. The layout is saved for that controller model, so
  it works wherever the pad is plugged in, in every tab and preset, Easy mode
  included. The node's list shows what's learned, with × to forget an entry.

- **Controls of their own.** Anything on such a controller that isn't a
  gamepad control can be kept as **its own port** under a name you give it.
  It rides the Auto-Map bus too: a Remapper downstream can Learn it and shows
  it by name, and a Splitter can add it.

- **Everything the controller reports, not just what DirectInput reads.**
  Where the pad's HID description can be read, the fields DirectInput skips —
  vendor data, a built-in accelerometer or gyro, extra controls — show up in
  Learn too, under their own names where they have one. Learn also watches the
  pad's opaque vendor data, so a button or axis that only lives there can be
  learned like any other.

- **Motion setup for unknown controllers.** When the node spots a motion
  sensor (its readings never sit quite still), **Set up motion** walks you
  through six quick poses — flat, nose up, flat, right side down, flat, a turn
  on the table — and works out which axes are the accelerometer and the gyro,
  which way round they sit and how they scale, even when they're hidden in the
  pad's vendor data. The result drives the usual gyro and accel pins, so the
  calibration window, Gyro × and every motion module work with it.

- **3DOF to 2D: Edge turn.** In Pointer mode, turning the pad past a zone
  around the neutral pose (where Reset last put it) keeps the camera turning
  on its own, the way it was already going, until you come back in. Nothing
  switches at the zone: everything eases in past it over **blend**, so the
  gyro's feel bleeds into the edge's. **Ramp** works like a stick past its
  deadzone — the further out, the faster, up to **max** at zone + **ramp**.
  **Momentum** keeps the camera from slowing below the speed you turned out
  at (× gain): keep turning and it adds nothing, ease off and it makes up the
  difference, pull back to brake, with an optional **fade**. **Both** uses
  the two together. **gyro** sets how much of the gyro's own aim is left past
  the blend — 100% keeps it, 0% hands over to the edge like a stick. **X
  only** leaves pitch out. It measures the module's orientation, whose yaw
  can drift; Reset re-centres the zone.

- **Set Neutral Forward, as a card output.** On Choose's Gamepad tab under
  the motion inputs: while a card sends it, the pad (or pads — both Joy-Con 2
  halves behind a Combiner) feeding that card takes the way it points as
  forward. Only yaw is re-zeroed; roll and pitch stay on gravity. Let go and
  the new forward holds, so it re-centres a heading that has crept and works
  as a clutch while held. It applies to a pad's own orientation (Joy-Con 2)
  and to the one the 3DOF to 2D module computes.

- **3DOF to 2D: Auto orientation source, now the default.** Auto uses the
  device's own orientation when it publishes one and the module's computed
  one otherwise.

- **Calibrate Gyro, as a card output.** On Choose's Gamepad tab, beside Set
  Neutral Forward. Press it in game and a prompt over the game asks you to lay
  the controller (or controllers — both Joy-Con 2 halves behind a Combiner)
  flat, with a live scope of its gyro. Once it holds still a ring fills while
  its gyro is measured; the result is the pad's gyro offset, as the
  Calibration window's would be, in every tab, and the accelerometer is left
  alone. A spike or two doesn't stop it settling or skew the offset. Pick it
  up early and that pad starts over; press again to cancel. It stops after 45
  seconds if the pad never settles.

- **…then it checks for spikes.** The pad stays down a few seconds more while
  everything its spike filter is fed is recorded — before the filter, so the
  spikes it already removes count too — and marked on the scope as they're
  found. If there are any, the spike filter is set to the least that removes
  them all: the narrowest window, then the lowest sensitivity. No spikes, no
  change. Controllers whose connection has no spike filter skip this step.

- **The Calibration window checks for spikes too.** Starting a gyro
  calibration there now also records the pad for six seconds while it lies
  still and sets its spike filter the same way, with the result (and what the
  filter was before) under the filter's controls. Moving the pad restarts the
  check; it gives up after 30 seconds.

- **Calibrate Gyro from the Devices panel with a controller.** With a device
  card highlighted (cursor or selection, on any of its rows), West runs the
  same quick calibration on that pad; the button bar shows it when the pad has
  a gyro and is in the patch.

- **Step through a Virtual Menu with buttons.** Every menu now offers Next
  and Previous beside Show and Select wherever its targets are picked (and to
  JSM configs by `@` name). While the menu is open, each press moves the
  highlight one cell — row by row, or ring by ring clockwise on a radial menu,
  wrapping at the ends — and Select or letting go of Show picks it as before.
  While it's closed, each press picks the next cell straight away and flashes
  it up for the Linger time. Bind Previous to a chord to go both ways on one
  button.

- **Show: Never.** A menu set to Never doesn't appear at all, not even its
  selected cell: Next and Previous pick its cells unseen.

- **Badges on a menu's targets.** Show, Select, Next and Previous all wear the
  menu's icon; a small badge in its corner — an eye, a check, or an arrow —
  now says which is which, on mapping cards and in Choose.

- **Virtual DualSense Edge.** A new virtual controller, in the Devices panel
  and Easy mode's gamepad output: everything the Virtual DualSense does, plus
  the Edge's two back buttons and two Fn buttons. It presents as an Edge (its
  own product id, name and report), so games and Steam that support the Edge
  can read the extra buttons. Like a real Edge's, those four aren't standard
  buttons, so
  DirectInput and Windows' own gamepad API don't see them. A controller's rear
  paddles reach them through Auto-Map: Paddle L1 and R1 press the back
  buttons, L2 and R2 the Fn buttons.

- **USB audio & HD haptics on a virtual DualSense or Edge.** A new Audio &
  Haptics option on the pad (on its node, and beside the label of Easy mode's
  gamepad card) presents it as a wired pad
  with its USB audio — a speaker and haptics output, and a microphone — so
  games that author DualSense HD haptics stream them to it. The haptic
  waveform comes back out as the pad's HD Haptic amplitude and frequency, and
  through Auto-Map reaches a physical pad's HD rumble: a Switch Pro's, or a
  USB DualSense's. Turning it on the first time installs usbip-win2, the
  virtual USB host controller the pad sits behind, after asking: there's one
  Windows elevation prompt, and every USB device reconnects for a moment
  while it installs. Speaker audio and the
  microphone aren't routed anywhere yet. The pad can't outlive FlexInput, so
  "keep virtual controllers alive" doesn't apply to it.

- **A real DualSense Edge's back and Fn buttons.** They show up on its device
  node as Left/Right Back Button and Left/Right Fn, and travel on the Auto-Map
  bus as the paddle buttons, over USB or Bluetooth. The device is now named
  DualSense Edge too.

- **Gyro to Stick Rotation: Takeover.** Turn it on and the thumb aims as usual
  until the pad turns; from then the stick's direction is held where your thumb
  had it and only the gyro turns the aim, so a thumb that drifts while your
  wrist does the fine work moves nothing (the stick's length still follows the
  thumb). Push the stick out past the **Outer** zone, drawn as a ring on the
  circle, and your thumb has the direction back; centring the stick or the
  deadzone ends it too, and the next turn takes over again. How fast the pad has
  to turn is set beside it. The circle marks the aim while the gyro holds it.
  The JSM Config module has the same as `GYRO_STICK_ROTATION_TAKEOVER`,
  `GYRO_STICK_ROTATION_TAKEOVER_SPEED` and `GYRO_STICK_ROTATION_OUTER`.

### Changed

- **Unknown DirectInput pads move to a new device.** A pad that used to
  appear with a guessed layout now appears as a new device with Learn;
  anything wired to the old one needs re-pointing. Pads with a known mapping
  are unchanged.

- **3DOF to 2D: Device orientation no longer falls back.** A pad without its
  own orientation now gets none (and no Edge turn) instead of quietly getting
  the computed one — that's what Auto is for. Nodes saved on Computed before
  this didn't store the choice, so they open on Auto.

- **Much lower CPU use.** The processing engine does the same work about three
  times faster and the window redraws its graph about twice as fast, with the
  same results. On a Ryzen 7 3800X a typical preset went from 16–17% CPU with
  the window focused to about 5% (about 2% minimized). Heavy patches no longer
  outrun the engine at the default sample rate.

- **Lower memory use that no longer creeps up.** Text drawn at many sizes —
  resizing pinned widgets and overlay elements — filled a glyph cache that could
  reach about half a gigabyte before it was ever cleared, all of it system
  memory on integrated graphics; it now has a much lower ceiling. Icons drawn at
  many sizes are recycled instead of kept forever, undo history no longer keeps
  a copy of every scope's trace, and readouts no longer record a trace nothing
  shows.

- **Outputs follow input a polling period sooner, with fewer wakeups.** The
  engine used to run on its own timer at the sample rate, and each output sent
  to a virtual device came from the input polled the time before. Now it runs
  as each input poll arrives — every tick due by then, at the same sample rate,
  so the results are the same — and the outputs sent right after come from that
  poll: about 1 ms from poll to output instead of about 2 ms on a desktop at
  the default rates. It also wakes a quarter as often (500 times a second
  instead of 2000), so it interrupts a busy game less. A machine too slow to
  finish in time keeps the old behavior.

### Fixed

- **JSM: double presses at a normal pace.** `N,N = Y` needed the second press
  within 150 ms of the first press going DOWN, which left a 90 ms tap 60 ms for
  the gap — so most double taps came out as N's own binding twice (with
  `N = r e`: `r`, then a held `e`), and the double press seemed not to work.
  JSM counts the window from the tap's release (`DBL_PRESS_WINDOW`, 150 ms by
  default), and now so does FlexInput. A double press's own tap fires on
  release instead of waiting out a window, and a third press straight after a
  double is a fresh press rather than another double, as in JSM.

- **JSM: a press that switches tabs still taps.** `L3 = PS_L3' "L3.txt"\`
  switches on the press, and switching threw the press away, so its tap never
  came — and the new tab took the still-held L3 for a press of its own, firing
  that tab's binding on release instead (`L3 = PS_L3' "Base.txt"/` there sent
  you straight back). A tap that switched on release (`"Base.txt"/`) lasted a
  single tick, too short for a game to see. Now, as in JSM, a press keeps the
  binding it started with until its button lets go: the tab it started on
  finishes it — tap, hold, release — and the next press is the new tab's. A
  key held across a switch stays down until its button is released, then goes
  up.

- **JSM: `GYRO_OFF` and the other gyro actions work as binding outputs.** Bound
  to a button (`S = GYRO_OFF`), they lasted a single tick — the gyro blinked off
  and straight back on. They now last as a key would: while the button is held,
  until a toggle (`^GYRO_OFF`) is pressed again, from the hold of a tap/hold
  pair (`S = SPACE GYRO_OFF`), and for JSM's half second on a tap. The same goes
  for `GYRO_ON`, `GYRO_INVERT`, `GYRO_INV_X`/`_Y` and the trackball actions.

- **JSM: a setting in quotes works as a binding output.** `S = "GYRO_SENS = 2"`
  said it was "not a command this module runs". It is a console command, and now
  runs as one: from that press on the setting is changed, until `RESET_MAPPINGS`,
  a layer switch or an edit, with any modeshift held on top still having the last
  word. A bad value is an error on the line.

- **A Virtual DualSense added from the Devices panel has all its feedback
  outputs.** Its node came up with a DualShock 4's — rumble and light bar
  only — so a game's player LEDs, mic LED and adaptive-trigger effects
  couldn't be wired from it by hand. Auto-Map carried them all along. Nodes
  added before this keep their old outputs; add the controller again to get
  the full set.

- **HD haptics play on the DualSense they're for.** The haptic stream opened
  the first DualSense-named audio output it found, so with two USB DualSenses
  connected, one pad's haptics could play on the other. Each pad now opens the
  audio output that belongs to the same device.

- **The spike filter works on the Bluetooth dongle.** A Switch Pro connected
  through FlexInput's own dongle had no spike filter: the Calibration window
  showed its controls, but they did nothing for it. It now filters every
  report, takes the window's settings, and Calibrate Gyro can tune it.

- **Spike filter settings apply from launch.** A device's saved spike filter
  settings only reached it once its Calibration window had been opened; until
  then it ran on the defaults.

- **Learn shows up for every unknown controller.** A DirectInput pad SDL has
  no mapping for, but that FlexInput's other controller backend recognised —
  from its controller database, or as an Xbox pad by its name — stayed on its
  old device without Learn unless "Route all pads through SDL" was on. It now
  gets its Learn device either way, already set up from the community
  controller database's layout where that has one: the node lists it, and
  Learn changes any part of it. Anything wired to its old device needs
  re-pointing.

- **Easy mode: picking a second controller keeps the first.** On a preset
  that takes more than one input device, a controller that wasn't connected
  still held its port, and with no card of its own it couldn't be
  deselected — so picking another controller replaced the one you could see
  instead. A controller that isn't connected now gives up its port first. It
  keeps it while another port is free, so it's back on its own port when it
  reconnects, and the Port list marks a port it holds "(not connected)".

- **Easy mode: the input list scrolls with the controller.** Stepping down
  the input devices with the d-pad or left stick moved the highlight past the
  bottom of the list without scrolling it, onto the output cards. The list
  now scrolls to the highlighted card, Down goes through every input device
  before reaching the outputs, and the cursor and highlight only land on
  cards you can see.

- **Easy mode: the controller highlight stays under windows.** The glow
  around what the controller has selected drew on top of everything, so it
  showed through the Calibration window, Settings and any other window or
  menu opened over it. A window, popup or tooltip now covers it like the rest
  of what's underneath. The same goes for the field highlight and its label,
  the left panel's highlight, and the focus glow in the input/output picker.

## [0.15.8] - 2026-10-13

### Added

- **Media and volume keys as outputs.** Play / Pause, Previous and Next Track,
  Stop, Mute and Volume Down / Up sit on Choose's Keyboard & Mouse tab, top
  right where a keyboard has them, and JSM's `PLAY_PAUSE`, `PREV_TRACK`,
  `NEXT_TRACK`, `STOP_TRACK`, `MUTE`, `VOLUME_DOWN` and `VOLUME_UP` now send
  them instead of being greyed out. Learn picks them up from a keyboard's own
  media keys too. The virtual keyboard sends them from a third small device
  beside it, the way a real keyboard's media keys are their own part of it,
  and it comes and goes with the keyboard and mouse.

- **Timed outputs: gaps between picks, and a duration per pick.** In Choose,
  **+ Gap** (RT on a pad) puts a wait before the next pick, and the output list
  above the board can now be edited: click an element, or push Up past the
  board's top row with a pad, to delete it (North), retime a gap or give a pick
  its own duration (Up / Down, or the value box), or give it back the input's
  (West). "Ctrl, 50 ms, C" presses Ctrl, then C 50 ms later with Ctrl still
  down. A pick without its own duration lasts as long as the card's input does —
  held, the time gap's pulse, or the press replayed, by press mode — starting
  from its own place in the sequence. A pick can come again after a gap —
  "East, 50 ms, East" is two presses, the first let go just before the
  second. Once a draft has timing, Learn adds what you press to the end of it
  instead of starting a new chord. A gap is at least 1 ms — only Delete takes
  one out — and typing its value doesn't feed the keys to Learn. A sequence
  plays out once started; on a
  Normal card, **Hold** makes it one you have to hold through, cancelling the
  rest if you let go before its last pick. Works on Remapper, Lean, Touch
  Zones, Virtual Menu and Area Mapper cards. A gap shows as a stopwatch with
  its time under it, and an own duration as a badge on its pick — on the
  cards, in the draft before Add, and in the picker, whose chord previews now
  draw picks as their icons rather than names. Analog outputs ignore timing.

- **The Area Mapper on the screen overlay.** A new **Overlay** setting beside
  Presets shows the area over the game while it's in use — **While moved**
  (stick off centre, or a finger on the touchpad), **While touched**, or
  **Outside deadzone** (the point out of the first layer's centre cell) —
  with its cells, layers and cursor live, then fades once use stops. Off by
  default. **Position…** places and sizes it with the same editor as the
  Virtual Menu's overlay.

- **A hide/show eye on every controller.** Each gamepad card (and each
  device node in Advanced mode) has a HidHide eye: click it to hide or show
  that controller by hand, right-click to hand it back to automatic (hidden
  while remapped, per "Hide original controllers"). It's greyed out, with
  the reason, where HidHide can't help — Xbox / XInput pads, Joy-Con 2,
  FlexInput's own virtual pads, or no HidHide installed. A new setting,
  **Keep controllers hidden after FlexInput exits** (Never / Only manually
  hidden / Always, default Only manually hidden), decides what stays hidden
  once FlexInput closes.

- **A default lightbar colour for DualShock 4 and DualSense.** A colour
  swatch beside the eye on their cards: click to pick a colour, right-click
  to clear. The pad shows it whenever no game or module is driving its
  lightbar, and gets it back after a reconnect.

- **A default adaptive-trigger effect for DualSense.** In the Calibration
  window each trigger has a **Default adaptive mode** picker — JSM's seven
  effects, with a fader per number. It holds whenever nothing else (a game,
  a module, a wire) puts a value on that trigger.

- **Combiner fuses rigidly joined motion sensors.** The Combiner's new
  Motion section has a **CORRELATE** mode for IMUs fixed together — two
  Joy-Cons in a grip, an IMU strapped to a pad. It learns how each one is
  mounted from their gyros, then averages them, weighting each by its own
  noise, with a **noise gate ×** control to silence what can't be told from
  noise. Until the fit is good, the top port is used alone.

- **Response curves on gyro and accel read in °/s and G.** A curve fed by
  a pad's gyro or accelerometer — directly or through a Splitter, 3DOF to
  2D, other curves or sub-patches — now shows its graph in physical units
  and works on the sensor's whole range; In / Out only zoom the graph and
  no longer rescale the signal.

- **3DOF to 2D can use the device's own orientation.** "3D source:
  Computed / Device" passes through the pad's fused orientation (Joy-Con 2
  computes its own), with Reset re-zeroing it.

### Changed

- **Settings is grouped into sections, with a jump list.** A list on the left
  names every section — Display, Workspace, Gamepad navigation, Gamepad and
  Keyboard shortcuts, Pin & overlays, Controllers, Hide controllers, Virtual
  output, Device defaults, Performance, MIDI, Folders and About — and clicking
  one scrolls the page to it. Scrolling the page lights up the section you're
  in. Settings that had ended up under the wrong heading moved to where you'd
  look for them: the keyboard hotkeys sit together, the folder pickers sit
  together, and the HidHide options have their own section. When HidHide isn't
  installed, that section is marked ⚠ in the list and opens with a warning, a
  **Download HidHide** link and a **Check again** button, so a fresh install is
  picked up without restarting FlexInput.

- **New defaults for a fresh install.** Gamepad UI navigation starts on, "Keep
  hiding through disconnects" starts on, and three gamepad shortcuts come
  bound: **Home + D-pad Right** toggles the config overlay, **Home + D-pad
  Up** the info overlay, and **Home + D-pad Down** pins FlexInput on top. An
  existing settings file keeps the choices already saved in it.

- **Contrast defaults to 0.50**, a little lighter than before, which reads
  better. Double-clicking the Contrast slider now resets it to 0.50.

- **Mapping cards say what time gap, Hold and Turbo do.** Each one's tooltip
  now explains it for the card as it's set — the press mode, "in order", a
  threshold, timed outputs, and the other two options — and, when it's greyed
  out, why it does nothing there. With a pad, the focused option shows its tip
  too. An analog card with a manual threshold now greys out Hold and the time
  gap (unless Turbo is on), since its output is simply held past the line.

- **Choose with a pad: "+ Gap" is reachable, fine steps, legend at the
  bottom.** "+ Gap" is the output list's last stop (South adds the gap), and
  Up past the board reaches it even before anything is picked. West toggles
  fine 1 ms steps for gaps and durations, as on every other value the pad
  edits; stepping a duration below its smallest gives the pick back the
  input's. The picker's button hints moved to the bottom legend bar, worded
  for what has the focus.

- **Redesigned gamepad cards.** The UI-navigation toggle is now a large
  icon under the pad icon, faded while off; the device name gets a fixed
  two-line area; and the Port selector always shows, even on single-input
  presets. Advanced-mode device nodes get the same layout. The single
  **Deadzone** on a card sets both sticks, and turns orange while they
  differ.

- **Calibration window.** Each stick has its own deadzone slider, and the
  Rebound filter sits under the stick's Start / Reset buttons. The window
  follows its real width and, dragged narrow, scales its contents down
  instead of reflowing and bouncing back. Gyro calibration now skips the
  accelerometer by default — an accel offset is only right when measured on
  a perfectly level surface; untick **skip accelerometer** to include it.

- **Curve editing aids.** Abs curves only take the upper end of each range
  (the lower ones grey out). In / Out ranges and grid H / V counts each have
  a link toggle, on by default, so both ends scale together. Grid labels
  take the decimals their spacing needs and stagger over two rows; dots show
  their output value with labels on or while dragged; hovering (mouse or
  gamepad cursor) shows a live input → output reading. Snap also catches
  where grid lines cross the 1:1 line, and with Snap on the d-pad steps a
  dot to the next one; double-clicking a dot puts it on the 1:1 line. The
  reference line is always the true 1:1 line. Log / Exp is one shared
  slider: Ctrl+click types a value, and dragging shows the power it applies.

- **Combiner takes motion whole from one port.** Gyro, accel and
  orientation are now one Motion section. The default **SORT** takes all of
  it from the top port carrying motion, so a resting pad's deadzoned gyro no
  longer hands single axes to the next port and mixes two sensors axis by
  axis. A per-pin policy still overrides.

- **Joy-Con 2: orientation baseline instead of a 60 s capture.** Calibration
  offers **Set Current Orientation as Baseline** (under half a second, with
  pointing / charging-grip instructions); drift is learned on the fly, and
  Clear also drops an old drift value. The halves show as Left / Right
  Joy-Con in the 3D viewer, both together as a Joy-Con grip, and their SL /
  SR buttons animate.

- **The "Pair Joy-Con 2" setting is gone.** Joy-Con 2 always pairs on first
  connect now, over the Bluetooth dongle and over Windows' own Bluetooth
  alike, so a button press reconnects either way.

### Fixed

- **A card that sends the same output twice keeps both after a reload.**
  Loading folded old MIDI velocity / aftertouch picks into their note and, on
  the way, dropped every repeated pin on a card, so a timed "East, 1 ms, East"
  came back as a single East. Only a repeat that fold itself makes is dropped
  now, and its timing goes with it.

- **Two pads driving the UI together act as one controller.** With gamepad
  navigation on for more than one pad — a split Joy-Con pair, say — a press on
  the half that wasn't used last no longer takes two presses, and a held button
  (North to bend a curve) stays held while the other half steps the d-pad. All
  nav pads are now read together each frame; the last one used only picks the
  legend's button glyphs and drives the gyro cursor.

- **Joy-Con 2 accelerometer read 0 g on every other report.** Retail halves
  interleave reports without motion; the accel now holds through them as
  the orientation already did.

- **Joy-Con 2 had no "Gyro ×" row** on its card, device node header or in
  gamepad navigation.

- **A game could black out a DualShock 4 / DualSense lightbar or drop its
  trigger effects.** The virtual DS4 and DualSense now take the lightbar and
  trigger effects from a game's report only when the report marks them
  valid, as the hardware does. A game that never sets them no longer forces
  the bar black, and a rumble-only report no longer clears a colour or a
  trigger effect set earlier.

- **A Combiner inside a sub-patch showed no Motion section**, as its inputs
  weren't traced out through the sub-patch's inlets.

- **Two 3D viewers on screen interfered** — each painted the other's x-ray
  ghost and they shared one depth measurement.

## [0.15.6] - 2026-10-08

### Added

- **Choose… — pick either side of a mapping from a board.** The alternative to
  Learn, replacing Special… and Assign…: on a Remapper card it picks the input
  or the output (West, or a click on the side's caption, switches), on a Map
  Action card the input, and on Lean, Touch Zones, Virtual Menu and Area
  Mapper cards the output. What can't sit on the side being chosen greys out —
  keys and the mouse as an input, the pad's motion as an output. The board is
  split into **Keyboard & Mouse**, **Gamepad** and **Macros** tabs (click them,
  or LB / RB with a pad), and its pad is drawn as the pad the input comes from,
  or as the device the output goes to — Xbox when there's neither.

- **The pad's motion as a Remapper input.** Choose's Gamepad tab offers
  **Gyro** (how fast the pad pitches, yaws or rolls), **Accel** (the pad pushed,
  shaken or thrust, with gravity taken out) and **Tilt** (how far the nose is
  raised or the grip dropped, in degrees), each as a two-way axis and as one
  direction at a time. They're analog, so a card takes them through its
  response curve and threshold; under the curve, each family's **100% =**
  value sets its range (360 °/s, 1 g and 45° by default) and **Log/Exp** bends
  it the way the Response Curve module's does. Reading the pad's motion takes
  nothing off the bus: a gyro-to-mouse further down the same Auto-Map wire
  keeps working.

- **A whole stick as a Remapper input.** Onto the other whole stick it moves
  that stick as it is — one card swaps the sticks; onto anything else it counts
  how far it's pushed, any way. The stick it's taken from stops passing
  through.

### Changed

- **Learn hears your physical keyboard wherever the focus is.** A key used to
  be learned only while a FlexInput window had keyboard focus, so learning a
  key output from the config overlay over a game didn't work. Learn now reads
  the keyboards themselves, leaves out FlexInput's own virtual keyboard and the
  keys it sends, and learns Shift, Ctrl, Alt and Win as the left or right one.
  Touch Zones, Virtual Menu and Area Mapper's gamepad learn hears keys too.

- **"Pause virtual mouse when you move a physical mouse" listens to the other
  mice.** It used to guess from where the cursor was, so a game moving the
  cursor, or any lag in reading it, counted as a physical mouse and froze the
  virtual one at random. It now reacts only to input from another mouse or
  touchpad (a resting sensor's jitter doesn't count), and pauses only pointer
  movement: virtual clicks, scrolling and keys go through.

- **Smooth Scroll X/Y scroll in whole notches.** Windows never switched on the
  virtual mouse's high-resolution wheel, so it's gone and the virtual mouse is
  back to a plain wheel; Smooth Scroll and Scroll X/Y (move) round to whole
  notches. The virtual mouse is recreated once on first launch.

- **The virtual keyboard and mouse no longer outlive FlexInput.** They're now
  removed when it closes, even with "Keep HIDMaestro virtual controllers alive
  after FlexInput closes" on (see Fixed).

### Fixed

- **A stick direction as an output didn't move the stick.** A Remapper card in
  any press mode but Analog, a Touch Zones zone or a Virtual Menu card sending
  e.g. Left Stick Up only flagged the direction, and no virtual pad reads that.
  It now pushes the stick fully that way while the card is on.

- **Left clicks dropped while a key binding was held.** On a PC with a
  Precision Touchpad, Windows took FlexInput's virtual keyboard for the
  machine's built-in one and turned on touchpad typing protection: while any
  key was held, and for about a second after, it dropped left clicks — the
  virtual mouse's and the touchpad's own. The virtual keyboard and mouse now
  show up as their own external devices, like a plugged-in USB keyboard and
  mouse, so they're treated no differently from one. They're recreated once on
  first launch.

- **A Remapper drops the keys of the module in front of it.** Keys like W from
  an Area Mapper (or another Remapper) wired into a Remapper never reached the
  output; only pad buttons, sticks and MIDI passed through. They pass through
  now, and a Remapper card can take them as input like any other pin.

## [0.15.5] - 2026-10-04

### Added

- **Two-way Response Curve: a Hyst graph.** Next to the Up and Down tabs, the
  **Hyst** tab draws how wide the hysteresis band is along the input — e.g. a
  narrow band near rest and a wide one across a noisy adaptive-trigger
  resistance shelf. One dot is a flat band set by the Hyst value (dragging it
  is the same setting); with two dots or more the value box greys out until
  you remove dots down to one. Both curves show dimmed behind it.

- **Two-way Response Curve: Peak hold.** A pad reports every few ms, so a fast
  pull steps right over a narrow peak on the curve (a short pulse at the top of
  a trigger pull), and a single report on it is too short for a game to catch.
  **Peak hold** puts out the highest the curve got across each step and keeps
  it up for at least the set time; a press that had to clear the band still
  catches the peak it came up through. Its own ↕ ↑ ↓ picks the curve it holds
  on — the press (Up) by default, as a hold on the Down curve would also delay
  a release. A flip between curves drops it at once.

- **Two-way Response Curve: which flip the band guards, and Start on Up.** ↕ ↑
  ↓ on the Hyst row picks whether a press, a release or both have to clear the
  band (the other flips at once). **Start ↑** puts the curve on Up whenever the
  input is at rest, so a pull from rest follows the Up curve from its first
  sample with no band to clear.

- **Easy mode: each input device's preset port.** On presets with several
  AutoMap inlets, device cards gain a **Port** row under Calibrate, named after
  the sub-patch's inlet; picking a port another device holds swaps the two, and
  the pad's navigation steps through them. MIDI input cards get the same row.

- **RWS Aim: a Flick output.** The flick can go out on its own pin, so it can
  drive something other than the aim. **out** picks where it goes: the
  **Flick** pin in mouse counts (the default), the Flick pin as stick
  deflection — a flick faster than full tilt carries the rest of its turn
  over, so it still lands where you pointed — or **Mouse + Stick**, added into
  both aim outputs as before.

- **RWS Aim: a Flick On input.** Switching it off hands the flick stick back:
  no flick, no Stick aim, and no suppression of the stick, so it behaves as a
  plain stick again — for a mode shift such as a weapon wheel. Unwired, it's
  on.

- **RWS Aim: a speed gate between Stick aim and the flick.** With **flick
  within** set, every push out of the centre is judged by how fast it reaches
  the flick deadzone. Within the time it's a flick: the Stick aim it made on
  the way out is dropped, so the flick lands clean, and Stick aim stays off
  until the stick is back at the centre. Slower, it's steering: the aim held
  back while deciding catches up over the smoothing time. **slow = aim only**
  keeps a steering push from flicking until the centre — past the deadzone it
  aims at full rate — so the stick steers like a normal aim stick and a fast
  push still flicks.

- **RWS Aim: flick stabilise and forward deadzone.** **stab** steadies a
  thumb's tremor while the flick stick is held out and rotated; a deliberate
  sweep opens it up, and whatever it is still holding back is turned when you
  let go. **fwd ±** lets a flick pushed near straight up engage without
  snapping, so the stick is primed to rotate — a 360° with the stick, say.

- **Stick rebound filter.** A stick let go from a push springs back fast enough
  to overshoot the centre, reading for a moment as pushed the other way — a
  flick stick turns back, a stick → key mapping taps the opposite key.
  **Rebound filter** in the Calibration window's stick section treats a stick
  that springs back to the centre as centred on the far side for the set
  window, then inside the inner 15% for three windows more. Steering slowly
  through the centre is never filtered, and pushing back out the way you let
  go passes at once.

- **3DOF to 2D: Roll mix.** Pitch+Yaw can mix a share of roll into the turn,
  the JSM module's `ROLL_CONTRIBUTION` with the same percentage and sign:
  positive puts back the turn a grip with the far edge raised loses into roll,
  negative makes rolling right turn right, like a wheel.

- **3DOF to 2D: a neutral hold.** **Hold°** P / Y / R says how the pad sits
  when you hold it at rest, and the 2D outputs and Lean are measured from
  there instead of from flat. In Pitch+Yaw and Pitch+Roll the gyro axes and
  gravity are both re-measured about the hold (the JSM module's
  `LOCAL_AXIS_OFFSET`, on all three axes) — a handheld tilted back 40° takes
  P 40. In Player and World only gravity turns, moving which way counts as
  down — lying on your right side with the pad held normally takes R 90. The
  3D Orientation output stays physical. Both rows can be pinned and driven
  from a pad.

- **Controller 3D: a motion cue.** Moving the pad — not turning it — slides
  the model briefly the way it went, and it drifts back. **Motion cue** sets
  how far (0 turns it off). It reads the accelerometer in world axes using the
  wired orientation, so it stays off when no orientation is wired.

- **Virtual Keyboard & Mouse: smooth scrolling.** **Smooth Scroll X/Y
  (rate)** scroll like Scroll X/Y (1.0 = the same notches per second) but in
  eighths of a notch instead of whole ones, and **Scroll X/Y (move)** take a
  scroll distance in notches, like Mouse XY (move) does for the pointer. The
  virtual mouse now reports a high-resolution wheel; FlexInput reads the
  multiplier Windows applies and scales to it, and falls back to whole notches
  if there is none. The virtual mouse is recreated once on first launch.

- **Virtual Keyboard & Mouse: Gamepad touchpad → trackpad.** Off by default,
  on the node and the Easy-mode Keyboard and Mouse card. The touchpad of the
  pad feeding the output works as a laptop trackpad: one finger moves the
  pointer, two fingers scroll smoothly, a tap is a left click and a
  two-finger tap a right click, and pressing the pad clicks (right with two
  fingers down). On the node, **Pointer ×** and **Scroll ×** set the speeds
  and **Reverse scroll direction** makes fingers up scroll up. It adds to
  whatever else drives the mouse.

### Changed

- **Scroll Up/Down/Left/Right scroll one notch per press.** Held, they
  scrolled one notch every output tick (hundreds a second), and a press
  shorter than a tick could be lost. Each off→on is now exactly one notch,
  however long it's held — a JSM `SCROLLUP` included, which scrolled about
  twenty.

- **Two-way Response Curve hysteresis reworked.** The curves are now read at a
  held point that follows the input with no lag in the direction it's moving
  and stays put while the input comes back by less than the band, so input
  noise smaller than the band never moves the output; coming back further
  flips to the other curve. Slow reversals are caught however slowly they come
  (the old detector's time window is gone, and with it the Hyst ms field). The
  graph shows the band live behind the point, the raw input as a tick under
  the graph, and the point on the curve the engine is actually on.

- **Two-way Response Curve presets save the whole setup.** A `.fxc` preset
  held only the lane being edited; it now carries both curves, the Hyst graph
  and every hysteresis and Peak hold setting, and Load restores them all.
  Older presets load into the edited lane as before.

- **RWS Aim's flick has no checkbox any more.** It's on wherever its output
  goes — Mouse + Stick, or a wired Flick pin — and a line under the flick rows
  says when it's off and why. Patches and presets with Flick ticked become
  Mouse + Stick; unticked ones get the Flick pin, which stays off until you
  wire it, so Stick aim keeps the stick's whole range as before.

### Fixed

- **3DOF to 2D: drift fix pulled a tilted pad to its mirror image.** Held
  still 30° nose-up, the 3D model swung to 30° nose-down within a few seconds:
  the correction read the accelerometer as if it shared the gyro's signs,
  which it doesn't. It now holds the pose and takes only real drift out.

- **3DOF to 2D: Player and World lost the turn on a tilted pad.** Turning
  about gravity read as `cos 2×tilt` of the real turn — half at 30°, nothing
  at 45°, backwards beyond — for the same mix-up. A turn now reads whole
  however the pad is held; lying flat nothing changes.

- **Two-way Response Curve fired its short pulse on release, and missed it on
  the pull.** The old direction detector switched curves late and read the
  previous curve at the new input on the way, so a quick pull lost a pulse at
  the start of the travel and a release could fire one.

- **Selector with Interp on blended Vec2 inputs to zero.** It now interpolates
  sticks component-wise.

- **A device keeps its Easy-mode port when another device is removed.** A
  device on port 2 no longer slides to port 1 when the device on port 1 goes.

- **RWS Aim's stick aim no longer mutes the flick stick for every other
  module.** Outside a calibration sweep, only "Suppress flick stick" decides
  whether it's held back. The 360° calibration sweep also counts the flick
  stick circled round its edge on top of the gyro.

- **The config overlay let the wrong device through on patches combining
  devices.** Tweaking a gyro curve — or running an RWS calibration sweep —
  passed through the first device on the tab (a MIDI port, say) instead of the
  pad the gyro comes from, so the gyro never reached the game.

- **A 180° flick no longer turns straight back.** Let go, the stick springs
  past the centre to the opposite side while the flick is still held through
  the dip, and that was tracked as a half turn back.

- **RWS Aim's flick rows work from the pad.** The focused field gets its
  highlight, and Stick aim and its multiplier can be reached.

- **Scroll Up scrolled down on the SendInput keyboard & mouse.** The fallback
  output (used when the HIDMaestro keyboard & mouse can't be created) had the
  vertical wheel reversed; up is up again.

## [0.15.4] - 2026-10-03

### Added

- **Gyro to Stick Rotation.** A module on a device's AutoMap bus for finer aim
  in twin-stick games: turning the pad turns a stick that is already pushed —
  the thumb picks the direction, the wrist fine-tunes it. The stick keeps its
  length; turning right turns it clockwise. Pick the stick (right by default)
  and what counts as turning: **Yaw**, the pad's own vertical however it is
  held, or **World**, the turn about gravity, so a pad pitched up towards you
  turns by rolling. **Sens** is degrees of stick per degree of pad, with
  **Invert**.

  While the stick is inside the **inner deadzone** it passes through untouched
  and the turn is dropped, so the next push starts from your thumb; a deadzone
  of 0 never drops it, and the turn keeps building even with the stick centred.
  **Absolute** (the default) holds the turn; **Relative** lets it fold back to
  your thumb once the pad stops turning, over a **Return** time — a quick flick
  of the wrist registers nearly in full, a steady turn holds the stick turned by
  its speed times the return time. **Stabilise** steadies a shaky thumb by
  smoothing the stick's direction: small back-and-forth wobble is held back
  while a deliberate sweep goes through, and the gyro's turn is never smoothed.

  A live circle shows the deadzone, the stick where your thumb has it and where
  the gyro has taken it, and the turn in degrees. Every row and the circle pin,
  the pad's navigation edits them, and tuned from the config overlay the stick
  and the motion sensors pass through to be felt.

- **The same in the JSM Config module:** `GYRO_OUTPUT = RIGHT_STICK_ROTATION`
  (or `LEFT_STICK_ROTATION`) turns that stick with the gyro instead of pushing
  it, at `GYRO_SENS` degrees per degree, with `GYRO_SPACE` (`LOCAL` for yaw,
  `WORLD_TURN` about gravity), smoothing, cutoff and `GYRO_OFF` all applying.
  New settings `GYRO_STICK_ROTATION_DEADZONE`, `GYRO_STICK_ROTATION_MODE`
  (`ABSOLUTE` / `RELATIVE`), `GYRO_STICK_ROTATION_RETURN_TIME` and
  `GYRO_STICK_ROTATION_SMOOTH_TIME`, each with help and a Tune slider. The Tune
  panel shows the same live circle. These are FlexInput's own and the editor
  says so on the line — a config using them won't load in JoyShockMapper.

- **Gamepad shortcuts keep their buttons to themselves.** The buttons of a
  shortcut you're pressing no longer reach the game or move FlexInput's gamepad
  navigation; each is released back when you let go of it. Home and Capture
  are held back whenever they belong to a shortcut, and so are the other
  buttons of their shortcuts while you hold them, so Home+D-pad never sends
  the D-pad to the game. A Home or Capture press no shortcut used reaches the
  game as a tap when you let go (after the gap of a Home double-tap shortcut,
  if you have one). New setting **Home button is FlexInput's only** (Settings,
  and the gamepad settings panel) keeps unused Home presses from the game
  altogether. Mic-mute can still be a shortcut on its own but isn't held back,
  as games bind it themselves.

### Changed

- **Auto renderer uses DirectX 12 on Windows on every GPU**, falling back to
  Vulkan and then OpenGL only if it fails to start. Vulkan drivers on Windows
  proved unreliable across versions and devices; it used to be the first
  choice on NVIDIA and Intel. A renderer picked by hand in Settings is kept.

### Fixed

- **A gamepad shortcut no longer also fires a shorter one inside it.** With
  Home long-press for the config overlay and Home+D-pad for Pin, holding
  Home+D-pad long enough did both. Holding the longer chord now cancels the
  shorter one for that press, and a shorter one set to fire on press waits for
  the release instead, firing only if the longer chord never happened.

- **JSM editor notes no longer have a gap in the middle.** Eight of the notes
  the editor puts on a line (on `SET_MOTION_STICK_NEUTRAL`, a rebound trigger,
  `ZL_MODE = X_LT`, `REAL_WORLD_CALIBRATION` and `IN_GAME_SENS`,
  `ROLL_CONTRIBUTION`, FlexInput's own settings and virtual-pad outputs) showed
  a long run of spaces mid-sentence.

- **A Switch Pro Controller on the Bluetooth dongle connects reliably when you
  turn it on.** Some connections dropped straight after the security handshake
  and the controller then stopped trying until power-cycled, sometimes several
  times in a row. The dongle no longer starts its own handshake on top of the
  controller's when the controller calls in; it waits and only steps in if the
  controller doesn't.

- **The Bluetooth dongle no longer garbles or loses messages from the radio.**
  A long message that arrived over two reads was split in half: its start was
  lost and the rest read as nonsense, sometimes taking the next real message
  with it. This affected Joy-Con 2 and Switch Pro connections on the dongle.

## [0.15.3] - 2026-10-03

### Added

- **Area Mapper.** A module on a device's AutoMap bus that lays one stick or
  touch point (picked in the header) onto an area of cells — a circle by
  default, or a rectangle — and gives each cell its own mappings, the Touch
  Zones / Virtual Menu cards, firing while the point is inside, as it enters, or
  as it leaves. The picked input is consumed; everything else on the bus passes
  through. A cell can count only while a touchpad is touched.

  Cells are laid out in rings (a circle) or rows (a rectangle), each split by
  its own borders. Drag a border to move it, double-click to centre it,
  right-click to add or remove one. With **Sym** on (the default) every edit is
  mirrored into the other quarters. A whole ring is one zone: its first border
  is a diameter that turns as one, the next makes four. A circle's ring border
  can be squared off toward a square, by blend or by rounding the corners; a
  rectangle's cell can be rounded into a bubble that pushes its neighbours'
  seams by its pressure.

  Any border can be a **gradient**: the cells either side crossfade across it,
  analog outputs taking the share and keys following the border's own PWM
  (alternating or independent), tap train or threshold.

  **Layers** (tabs, each with its own colour, cells and mappings) act on the
  same input together — an outer ring holding Shift whichever way you push,
  over a 4-way direction layer. The other layers show faintly, their mappings
  tinted in their colour. An **Analog** layer drives its keys from the push
  instead of its borders, for WASD that moves like a stick: by direction
  (steering between a key and the diagonal, so a full push never stops) or per
  key, with smooth pulses (every press and gap at least a minimum, so the game
  sees each one), a model of the game's own acceleration, or fixed PWM; the
  deadzone and the full-push ring are dragged on the field. One press mode can
  rule every card, and the whole module saves to and loads from a `.fxarea`
  preset. It pins, and the pad's navigation edits the field, the borders and
  the cards; tuned from the config overlay, the picked stick passes through to
  be felt and the other stick drives the editor.

### Changed

- **Analog time gaps go down to 1 ms.** A Remapper card's analog-mode time gap
  was floored at 10 ms, and its analog pulses at 20 ms.

- **A Virtual Menu ring that is one whole zone has no seam.** Its outline no
  longer draws a line from the centre to the rim.

### Fixed

- **JSM holds, taps and trigger timing keep working in a long session.** A JSM
  config's clock, counting from its last edit, lost its precision as it grew: at
  the 8 kHz processing rate it ran double speed after about half an hour and
  stopped after about an hour (at the default 2 kHz, after about two and four
  and a half hours). From then on no hold ever fired, a tap's key stayed down,
  and the trigger skip modes and flick stick lost their timing too. The clock
  now keeps time for as long as FlexInput runs.

- **A JSM tab pulled into another changes only the settings it names.** A
  config naming two tabs on lines of their own (`FF14.txt`, then `Gyro.txt`)
  lost every setting the first one made that the second doesn't mention — each
  went back to JSM's default, so `ZR_MODE = NO_SKIP` from the first tab read as
  `NO_FULL` and its full-pull bindings never fired. Settings the config itself
  made above an include were lost the same way. A tab now applies its lines
  over what is already set, as JSM loading that file does.

- **A JSM config's keyboard and mouse bindings keep working after you switch
  to the game.** Its keys and mouse pause while you type in its editor, so a
  binding under test doesn't type into it — but an editor clicked into before
  switching windows still counted as being typed in, and held every keyboard
  and mouse binding released for as long as FlexInput was in the background.
  The pause now needs FlexInput's window to have the focus too.

- **Modules in series on an AutoMap bus still know which pad they come from.**
  Behind two modules that republish the bus — two AutoMap curves, say — a node
  took the first one for its pad. A JSM node's Tune graph lost its gyro dot
  there, and anything else asking about the pad itself (the buttons it has,
  where rumble goes) asked a device that doesn't exist. Remappers, Touch Zones
  and Virtual Menus in a chain had the same fault.

## [0.15.2] - 2026-10-02

### Added

- **UI scale.** Settings → Appearance scales the whole interface from 50% to
  300%, on top of the Windows display scale, in steps that are finer near 100%.
  The slider only picks a scale; Apply sets it, so the window doesn't rescale
  under the pointer while you drag. Double-click the slider for 100%. Text is
  drawn at the new size rather than stretched, so it stays sharp. The window
  keeps its size and place across restarts at any scale. Ctrl +/−/0 no longer
  zooms the interface; the setting is the only control.

- **AutoMap Response Curve and AutoMap Two-way Curve.** Two modules that sit on
  a device's AutoMap bus and reshape one signal of it in place, passing every
  other signal through untouched. A dropdown in the header picks what to shape:
  a trigger or an axis gets the plain curve; a stick is shaped by its length,
  like the Vec Response Curve, with its X and Y pins kept in step; and Gyro,
  Accel, Touch 1 and Touch 2 are curved whole, one channel per axis, drawn on
  one graph with a legend naming the axes. Changing the pick keeps the curve as
  drawn, and can be undone. They pin, and the pad's navigation tunes them like
  any curve; tuned from the config overlay, only the picked signal passes
  through to the game — with a touch point's finger-down flag, so the game sees
  the finger land.

- **JSM configs can read Macro Output ports as buttons, and make the ports they
  name.** `@Name` now works on the left of the `=` too — alone (`@Jump = SPACE`),
  in a chord with this pad's buttons (`@Jump,E = SPACE`, `E,@Jump = SPACE`), as
  a modeshift (`@Aim,GYRO_SENS = 2`), or as the gyro's switch (`GYRO_OFF = @Aim`,
  `GYRO_ON = @Aim`, chorded too). A binding on it can switch config tabs like any
  other (`@Vehicle = "vehicle"`). Typically another JSM node bound to a
  different device drives the port (`S = @Jump`), so one config can turn a
  second device's inputs into chord buttons for another. The two nodes can run
  in either order: a port read before its driver runs takes the driver's value
  from the tick before.

  A port carries an amount, not just on and off. Written from a trigger, a MIDI
  knob or another port, it carries the pull (`ZL = @Throttle`); a bool is full
  on; a Vec2 — a stick or touch deflection a Touch Zones card writes — counts
  by its length. Read as a button it presses from halfway, or from the line's
  own threshold: `@Throttle>30` presses from 30%, `@Throttle>0` from any
  movement, and the threshold travels into chords and `GYRO_OFF = @Aim>20`.
  Bound to a value (`@Throttle = X_LT`, `@Throttle = MIDI_CC7`) it hands that
  value on and presses from any movement, as a MIDI knob does.

  **A JSM Config owns the macros its config names.** Every `@Name` it uses, on
  either side, that no Macro Output port or Virtual Menu entry in the tab answers
  to becomes one of the module's own macros — an Any port, carrying whatever
  drives it — with no Macro Output node needed. They are targets everywhere a
  Macro Output's ports are: Remapper cards, Touch Zones, every picker. The
  header's **Macros** button lists them, to give each an icon, a type, and an
  output pin under Auto-Map to wire like any other (a pin keeps its wires as
  others are shown and hidden). A macro is made the moment its name is
  finished — the caret leaves it (a space, an Enter, a click or an arrow away),
  the editor lets go of the keyboard, a word arrives from the pad's keyboard,
  or a config loaded with `@Name`s opens — never mid-word, and in a sub-patch
  window as on the canvas. Until then the name shows in yellow and its line
  waits, rather than reading as an error. Every JSM config in the tab can use
  any of them, whichever module made it. Changing a name where it stands
  renames its macro — the same macro, so its icon, its pin and its wires come
  along — unless another line or config still uses the old name, which then
  keeps it and the new name gets a macro of its own. One no config names any
  more goes on its own, unless adopted (an icon, a pin, or something else
  pointing at it). A config picks up a macro made or renamed after its last
  edit without being edited again. A Virtual Menu entry can still be pressed
  with `@`, but not read as a button, and the line says so. The command list and
  the pad's picker offer the patch's ports on the left of the `=` as well as the
  right.

### Fixed

- **A JSM config's touchpad is the right way up.** `TOUCHPAD_MODE = MOUSE`
  moved the pointer up when the finger went down, the touch stick did the same,
  and the touch grid's `T1` was the bottom-left cell rather than the top-left —
  on every pad with a touchpad, the DualSense and Steam Controller included.

- **A JSM config's keys pause while you type in its editor, wherever it is
  open.** With the same config drawn in more than one place — its node, a pin,
  the overlay, a sub-patch window — a copy without the keyboard could undo the
  pause the focused one had just set, so a binding under test could type into
  the editor.

- **Double-clicking the Contrast slider resets it to 0.** The slider never
  registered the double-click, though the hint under it said it would.

- **A JSM tab pulled in by naming it (`base.txt` on a line of its own) resolves
  its `@Name`s.** It was compiled without the patch's ports, so every `@` binding
  in it failed there while working in the tab itself.
  
- **The JSM Tune panel's graph marks the gyro speed the config actually aims
  with.** The dot on the sensitivity curve read the pad's raw rotation, so
  anything reshaping the gyro on its way in — an AutoMap Response Curve, say —
  changed the aim but never moved the dot. It now shows the speed the curve is
  read at, after the config's own gyro space and smoothing too, and rests at
  zero while the gyro is switched off.
  

## [0.15.0] - 2026-10-01

### Added

- **Full MIDI, both ways.** MIDI used to mean controller numbers and pitch bend,
  added to a MIDI node by hand. Every message now travels: notes with their
  velocity, aftertouch, 7- and 14-bit controllers, NRPN / RPN, bend, channel
  pressure, program changes, transport (start / stop / continue, plus whether the
  DAW is playing and its tempo) and exact SysEx messages — each on its channel,
  or on any channel. MIDI In and MIDI Out nodes have an Auto-Map port, so a MIDI
  controller feeds a patch like a pad does, and their Learn adds a pin for each
  message you play. A MIDI port is opened only while a patch uses it, so other
  programs can have the rest.

- **The Remapper maps MIDI to the pad, and the pad to MIDI.** A note, a knob or
  a bender can press a button, move a stick or type a key; a button, a trigger
  or a stick can play a note, turn a controller or send a program change. Learn
  captures either side by playing it — the output side from any MIDI In in the
  patch — and a **MIDI…** button builds a message by hand in a MIDI editor
  window that the mouse and the pad both drive. Each card sets the velocity of
  the notes it plays and the values a controller sends on and off; a card's
  MIDI chip opens the same window on that message.

- **Protection against MIDI feedback loops.** When a patch's MIDI In and MIDI
  Out are the same port, what goes out can come straight back in. A MIDI Out now
  sends only the MIDI a mapping produces unless its new **MIDI Thru** is on;
  echoes of what it sent are cancelled on a port paired with it; and a runaway
  loop mutes the port until you unmute it. The MIDI Out node shows ⚠ when Thru
  could loop, and **Settings → MIDI** lists the pairs it knows and any port it
  muted.

- **MIDI inputs in Easy mode.** MIDI input ports are listed under the gamepads,
  always after them, and can be chosen alongside a pad on a preset that takes
  more than one input.

- **JSM Config speaks MIDI.** `MIDI_*` names work on both sides of a binding —
  `S = MIDI_C4` plays a note, `MIDI_CC64 = GYRO_ON` turns the gyro on from a
  sustain pedal — with chords, modeshifts and every event modifier. New settings
  `MIDI_CHANNEL`, `MIDI_IN_CHANNEL`, `MIDI_VELOCITY` and `MIDI_IN_THRESHOLD`
  fill in what a name leaves out. Sticks, the touchpad (as an XY pad), the gyro
  and the accelerometer can send MIDI values (`LEFT_STICK_MODE = MIDI`,
  `LEFT_MIDI_X = MIDI_CC1`, …), and a trigger bound to a controller sends its
  pull (`ZL = MIDI_CC7`). `MIDI_PB_UP` / `MIDI_PB_DOWN` say which way a trigger
  or button bends. The editor's command list has a **MIDI…** row that writes a
  name for you, and SysEx goes behind `@` as `@"midi:sx:F0…F7"`.

- **A MIDI note is one thing: a key, and how hard it is pressed.** Its velocity
  and aftertouch are no longer separate messages to pick or learn — they are
  the note's own. On a card, a note is both a button and an analog input: its
  response curve follows the aftertouch (or the channel's pressure, or failing
  both the velocity) while the key is down, and its threshold sets the velocity
  a strike needs to count. Played from a trigger or stick, a note strikes with
  the value at the threshold and then follows it as aftertouch. Cards saved
  with a separate velocity or aftertouch pin are switched to the note. A note
  added to a MIDI node (or a Splitter / Collector) brings its velocity and
  aftertouch pins with it, and a note card's curve says what is moving its
  live dot — aftertouch, the channel's pressure, or just the velocity.

- **Flush stuck notes.** A MIDI In node's header has a **Flush** button that
  releases every note the port still holds — for a keyboard unplugged
  mid-chord, whose Note Offs never arrive.

- **Touch Zones, Lean, the Virtual Menu and Map Action speak MIDI too.** Zone,
  lean and menu cards can play MIDI (a **MIDI…** button, or learning from a MIDI
  controller), a lean can drive a controller by how far the pad leans, and a
  note or a knob can trigger a Map Action.

### Changed

- **The Analog press mode is offered only where there is something analog to
  pass on.** A Remapper or Map Action card of buttons alone has no movement for
  Analog to follow, so it no longer offers the mode, and loading a patch switches
  any such card back to Normal. A stick direction, a trigger or a MIDI knob —
  alone, or held with buttons — still gets it. Lean and Touch Zones cards are
  unchanged.

- **An Analog card driven by a trigger or a MIDI knob follows it.** It used to
  count the trigger as pressed only past half its travel and then drive the
  target at full strength; it now passes the actual travel from the first bit of
  pull, as a stick direction always did. Other press modes still switch at the
  card's threshold, as before.

### Fixed

- **Widgets pinned to the config overlay from an Advanced-mode canvas can be
  entered with the pad.** They could be highlighted but not opened, because only
  widgets inside a sub-patch — the Easy-mode case — were reachable.

- **The press-mode list opened from the config overlay shows over the game and
  closes when you choose.** It opened in the main window, behind the game, and
  the pad couldn't confirm or dismiss it.

- **Choosing an input with the pad in Easy mode keeps the others.** On a preset
  that takes several inputs, picking one with the pad removed every other input
  first; it now follows the same rules as clicking a card.

## [0.14.9] - 2026-09-29

### Changed

- **"Suppress touch + misc" is now "Suppress capacitive touch", and mutes only
  the capacitive sensors.** On a Steam Controller that is touch on the stick
  caps and the grips — the inputs you can't avoid brushing while learning a
  mapping. Trackpads, pad clicks and Misc buttons that are real switches now
  stay live with it on. It shows on the pads that have such sensors: Steam
  Controller, Steam Deck and HORIPAD for Steam. Patches that had it on keep it on.

- **JSM Config: `LOCAL_AXIS_OFFSET` is now the pitch of your neutral hold**, as
  in Steam Input's local space. It used to rotate the mouse output on screen,
  which fixed nothing anyone actually had. Now it says how far the pad is tipped
  from lying flat (positive = far edge raised, -90 to 90), and yaw and roll are
  measured about that hold: with the usual tilted grip, turning your body turns
  the camera fully instead of only its cosine share. Pitch is unchanged, and so
  is 0. A config that set it for the old meaning needs a new value.

### Fixed

- **The pinned JSM editor's tune panel follows the pad down the faders.**
  Walking past the faders that fit in a pinned editor left the selection below
  its edge, out of sight. The panel now scrolls to the focused fader, and once
  it is showing, the mouse wheel is left alone again.

- **Rumble now works on a Switch Pro Controller connected through the
  Bluetooth dongle.** That connection never sent rumble at all, and it never
  turned the controller's vibration on either.

- **A Switch Pro Controller on the Bluetooth dongle no longer gets stuck after
  a failed connection.** When a connection failed partway, often with a
  "protocol error", the link stayed half-open. The controller then stopped
  trying until you power-cycled it. Failed and silent links are now closed so
  the controller can reconnect. A controller that turns back on quickly is no
  longer ignored. When the controller and the dongle both start the security
  handshake at the same moment, the dongle now retries instead of giving up.

- **Gyro aiming through `mouse_move` is no longer ~4x too slow.** The engine
  and the mouse output run at different rates, and only one engine tick in
  (sample rate / polling rate) — 1 in 4 by default — reached the mouse. A JSM
  config now aims exactly as it does in JoyShockMapper. RWS Aim had the same
  loss, but calibration had absorbed it: **recalibrate RWS Aim `scale`, and any
  `REAL_WORLD_CALIBRATION` you measured with the JSM module's Calibrate**, or
  they will aim about 4x too fast. Values taken from JSM or GyroWiki are right
  as they are.

- **Touch Zones' Split pads mode can map the second pad.** Learn only watched
  the first touch point, so a gesture demonstrated on Pad B — the right pad of a
  Steam Controller — was never seen. Learn now follows whichever pad is touched
  and selects the zone on that pad. Pad B's click also works now: on a Steam
  Controller or Steam Deck it arrives as Misc 2, which Touch Zones reads as the
  second pad's click while Misc 2 stays available to other mappings.

## [0.14.8] - 2026-09-28

The JSM Config module arrives on `main` with this release. It first shipped in
0.14.5, and its entries there cover what it runs and how the editor works; this
release builds on them.

### Added

- **JSM Config: roll contribution and an axis offset for `GYRO_SPACE = LOCAL`.**
  `ROLL_CONTRIBUTION` now works under `LOCAL` as well as `YAW_PLUS_ROLL`, mixing
  its share of roll into whichever axis the `MOUSE_X_FROM_GYRO_AXIS` pick drives
  the turn with — with the default picks that is exactly `YAW_PLUS_ROLL`, but it
  keeps working when the turn comes from another axis. The new
  **`LOCAL_AXIS_OFFSET`** rotates the two mapped mouse axes together by any angle
  (positive counter-clockwise), so a pad held a little rolled turns the camera
  straight rather than diagonally — something the axis picks, which only choose
  whole axes, can't express. Both get a tuning fader when set. `LOCAL_AXIS_OFFSET`
  is FlexInput's own, and the editor says so on the line; the gravity spaces
  ignore both settings, and say that too.

- **Two-number JSM settings get a fader per number, and Select splits or joins
  them.** `GYRO_SENS`, `MIN_GYRO_SENS`, `MAX_GYRO_SENS`, `STICK_SENS`,
  `TOUCHPAD_SENS` and `GRID_SIZE` take one number for both axes or one each. A
  line with two numbers now shows two faders (H / V, X / Y, or cols / rows)
  instead of none. Select on the pad — or the small split / join chip on the
  fader — turns `2` into `2 2` (same meaning, now tunable apart) or joins a pair
  back to its first number. The config text is the only state, so a line typed
  with two numbers gets two faders without being asked.

  Select is taken by the JSM editor only while it is being edited; everywhere
  else it still opens Alt-Tab. That exception comes from a small table any
  widget can join, for Select or Start, so other widgets can take either button
  in their own edit context the same way.

- **All seven DualSense adaptive-trigger effects.** `BOW`, `GALLOPING` and
  `MACHINE` join off, resistance, the click and vibration — in JSM configs, and
  on the trigger pins everywhere else. Each trigger gains two pins,
  **Strength 2** (bow's snap force, galloping's second foot, machine's second
  amplitude) and **Period** (machine's), and the mode pin now names seven
  effects in sixths (0 off, ⅙ bow, ⅓ resistance, ½ galloping, ⅔ click,
  ⅚ machine, 1 vibration). The four original effects keep the values they had,
  so existing patches are unchanged. A game driving a virtual DualSense with
  any of the seven now reaches the physical pad too — the virtual pad decodes
  them all. The byte layouts follow Nielk1's `TriggerEffectGenerator`, the
  encoder JSM itself uses, and are tested against it byte for byte.

- **Trigger effects get a named fader per number, and fill in their own
  numbers.** A `LEFT_`/`RIGHT_TRIGGER_EFFECT` line puts one fader on the tune
  panel for each number its mode takes, labelled with what it does —
  `snap force (R BOW)`, `second foot (L GALLOPING)`, `period (R MACHINE)` — and
  held to JSM's range for that number. Changing the mode with Select (or typing
  it on the pad's keyboard) rewrites the numbers to fit: what the old and new
  modes share by name, like the start zone or the force, carries over and is
  brought into the new mode's range; what the new mode adds gets a default
  that is clearly felt; what it doesn't take is dropped. An end zone is kept
  past its start, and galloping's second foot after its first. Tuning one of
  these faders from the config overlay lets the triggers through, so the effect
  can be felt while it changes, and scrubbing a number with the stick keeps it
  inside its own range. The parser, the faders and the fill-in all read one
  table of each mode's numbers, so they can't disagree.

- **Select steps a JSM setting through its own words.** In the config editor's
  text pane, with the cursor on a setting's value — `GYRO_SPACE = ?`, say —
  Select cycles through exactly the words that setting takes (LOCAL,
  PLAYER_TURN, PLAYER_LEAN…), and South + Select goes back. The words are found
  by asking the parser rather than from a list of our own, so only what the line
  will accept is ever offered, in the order JSM lists them. Stick and trigger
  modes, gyro spaces and axes, orientations, light-bar colours, trigger effects
  and every ON/OFF setting work this way; numbers are still scrubbed with the
  stick. The bar at the bottom shows the hint only where Select has something
  to step through.

  With the keyboard, **Tab** does the same in the text editor: with the caret
  in or just after a setting's value, Tab steps to the next word it takes and
  Shift+Tab to the previous one, filling in a trigger effect's numbers just as
  Select does. The new word comes selected, so another Tab keeps stepping and
  typing replaces it. Where there is nothing to step through, Tab types a tab as
  before.

- **Calibrate RWC's 360° can be turned with a stick as well as the pad.** While
  the sweep runs, circling either stick round its edge turns the camera too —
  JSM's own flick-stick calibration, working alongside the gyro rather than
  instead of it: the stick does the coarse turning without spinning the whole
  pad round, and the pad lines up the finish. Every degree the stick sweeps
  turns the game one degree at the current calibration, just as a degree of pad
  rotation does, so the two simply add. The config needs no flick stick of its
  own. Pushing out only sets where the count starts, so there is no flick jump
  to spoil it, and both sticks are held still on the output while it runs.

### Fixed

- **JSM trigger-effect forces mean what they mean in JSM.** JSM's forces run
  0-8, where 0 is no effect and 1-8 are the pad's eight levels; they were taken
  one level too strong, and a force of 0 still resisted. A zero force or
  frequency now switches the effect off and says so on the line, and a number
  outside JSM's range for its position is an error naming it, rather than
  being sent to the pad as it stood.

- **Scrolling the JSM tune panel with the left stick no longer nudges every
  fader it passes.** Once the stick moves the selection it edits nothing until it
  has been back to centre, and sideways drift under 20% never edits. The stick
  also engages from 20% instead of 50% in these editors, for finer adjustment.

- **The JSM curve graph's axis labels have room.** The speed axis's name sits on
  its own row under the numbers instead of on top of them, and the sensitivity
  axis is named, up the inside of its left edge.

- **`STICK_SENS` and `TOUCHPAD_SENS` get tuning faders.** Both are single
  numbers the module runs, but neither had a slider range, so the tune panel
  skipped them. Tuning `STICK_SENS` also hands the aiming stick to the game, like
  the other stick-aim settings, so the change can be felt while dragging.

- **The JSM tune panel's faders track the right setting in the config overlay.**
  Since the Calibrate RWC row became the panel's first field, the overlay was
  reading the focused fader one slot off, so tuning one setting passed through
  the pad input of the setting below it.

- **A Steam Controller's gyro no longer goes dead after assigning a virtual
  output.** Its IMU is switched on by a one-time command, and the pad could lose
  that setting — typically when Steam Input reconfigured it as the controller got
  hidden for the new output — while buttons and sticks kept working. FlexInput
  now notices a frozen gyro/accel stream on any SDL-read pad and switches the
  sensors back on. The old re-enable retries for wireless pads never actually
  reached the controller; this replaces them.

- **"Suppress touch + misc" shows on the Easy-mode input card.** It was only in
  the Advanced-mode device node, so a Steam Controller in Easy mode had no way to
  mute its trackpads and grip sensors.

## [0.14.6] - 2026-09-24

### Added

- **The JSM Config tune panel can calibrate its own real-world calibration.**
  Under the sensitivity curve there is now a **Calibrate RWC** row; open it (a
  click, or South on the pad) and it unfolds into the same measure calibration
  RWS Aim carries, stacked to fit the panel's narrow column — method and output
  on one row, the snapshot reference on the next, guidance under that. Turn the
  camera the amount it asks for and Finish, and the constant that would have made
  that a 1:1 physical rotation is solved from how far the pad really turned:
  **Mouse** writes `REAL_WORLD_CALIBRATION`, **Stick** writes
  `VIRTUAL_STICK_CALIBRATION`. `IN_GAME_SENS` is part of the sum — JSM divides
  the calibration by it everywhere it aims, so the answer is multiplied back
  through it and a config that never sets the command is simply the neutral case
  of 1. The answer lands in the config text, on its own line if the config never
  had one, so it shows on its own fader and travels with the config.

  While a sweep runs the config's own aiming is set aside and the game is driven
  from the raw pad rotation at the calibration the config has now — a sensitivity
  curve, smoothing or acceleration folded into the measurement would make it
  wrong, and a curve would make it unsolvable. Only the axis being measured
  moves, and the output that isn't being calibrated is held still, so a config
  that drives both can't turn the camera twice. A stick pushed past full
  deflection mid-sweep is reported rather than solved, because past that point
  the game turns slower than the pad does. The pad flow is RWS Aim's, button for
  button: ◄► method, ▲▼ output, Y snapshot, A start, A finish, B cancel. The
  panel can also be pinned on its own into the config overlay, which is where a
  sweep is usually run.

### Changed

- **Gamepad guidance names buttons with the pad's own glyphs.** The JSM
  calibration panel and RWS Aim's both spelled their controls out as letters and
  arrows — "A = Start · ◄► method" — which is right only on an Xbox pad, and
  worst on a Switch Pro, where the letter exists but is in the other place. They
  now draw the connected pad's own button art, restyling with it the way every
  other `gp:` icon in the app does, and fall back to a word for a button no
  family has art for.

### Fixed

- **The JSM calibration panel can be backed out of.** East closed the whole
  editor instead of the panel, so the tuning faders underneath became
  unreachable — and since the panel was still open, re-entering the editor
  dropped straight back into it. East now folds the panel away (or cancels a
  running sweep) before it means "leave the editor", the same arrangement the
  command list has. Up/Down flipping the Mouse/Stick output is edge-triggered
  too, so holding a direction no longer flips it back and forth.

- **The command list scrolls to the pad's selection in the config overlay.**
  Walking the list past the first few rows moved the highlight out of sight
  rather than scrolling to it. The list's state is shared between the pinned
  overlay copy and the one on the canvas, so whichever drew first consumed the
  "scroll to the highlight" flag and left the other stuck; each now remembers the
  row it last brought into view, so both follow the selection and neither fights
  the mouse wheel.

- **A patch saved mid-calibration no longer resumes the sweep when it loads.**
  An RWS Aim or JSM Config node saved while measuring came back measuring —
  driving the mouse from the gyro the moment the patch opened, with the widget
  that stops it nowhere on screen. A sweep is something you are doing rather than
  a setting, so it is stopped on load; the method and output it was set to are
  settings and still persist.

## [0.14.5] - 2026-09-22

### Added

- **JSM Config: run a JoyShockMapper config inside a patch.** A new AutoMap
  module whose body is the config text itself: tabs with Load / Save, each line
  tinted by what the parser made of it, and the lines worth explaining listed
  underneath. Put it on an AutoMap wire and it applies the config to the bus by
  JSM's own rules, then republishes the bus. It either passes through whatever
  the config never mentions or, with **strict** on, publishes only what the
  config says, which is how JSM behaves when the pad is hidden from the game.
  The press rules, timings and chord layering are ported from the
  [JoyShockMapper](https://github.com/Electronicks/JoyShockMapper) 3.6.2
  source rather than its README, and JSM's own `GyroConfigs/xbox.txt`,
  `Desktop.txt` and `Xbox.txt` load without errors and play. What runs:
  - **buttons**: tap and hold, every action and event modifier, chords,
    simultaneous and diagonal presses, double press, turbo, and JSM's timing
    settings. A later binding for a button replaces an earlier one, as in JSM,
    and the line that loses says which line replaced it;
  - **triggers**: the threshold, the hair trigger, and the dual-stage full pull
    with every skip mode and `TRIGGER_SKIP_DELAY`;
  - **sticks**: `NO_MOUSE` in JSM's eight sectors, `SCROLL_WHEEL`, ring modes,
    deadzones, `STICK_AXIS_X/Y`, `CONTROLLER_ORIENTATION`, stick `AIM`, flick
    stick and `MOUSE_AREA`;
  - **gyro**: gyro mouse with the sensitivity ramp, smoothing, cutoff,
    trackball, `GYRO_ON` / `GYRO_OFF`, the four gravity gyro spaces, the lean
    buttons and the motion stick;
  - **virtual-pad output**: `LEFT_STICK` / `RIGHT_STICK`, the
    `*_ANGLE_TO_X/Y` and wind modes, `GYRO_OUTPUT` and `FLICK_STICK_OUTPUT` to
    a stick, `X_LT` / `X_RT` trigger pass-through, `VIRTUAL_STICK_CALIBRATION`,
    and the undeadzone, unpower, scale and angle settings. Gyro and stick add
    in degrees per second of camera turn before becoming a stick position, so
    they can share one virtual stick without clipping each other;
  - **touchpad**: a grid of buttons (`GRID_SIZE`, up to `T25`), a relative
    stick per finger, mouse mode, and the touchpad as a third dual-stage
    trigger (a touch is the soft pull, a click the full one);
  - **modeshifts**: any setting the module runs can be chorded
    (`ZL,GYRO_SENS = 4`), resolved as JSM resolves them;
  - **feedback**: rumble, the light bar and four of JSM's seven adaptive-trigger
    effects (`OFF`, `RESISTANCE`, `SEMI_AUTOMATIC`, `AUTOMATIC`) go back to the
    physical pad and replace the game's own. With `RUMBLE` on, the game keeps
    the rumble;
  - **layers**: each config is a tab, and a quoted config file name switches to
    that tab or includes it. `RESET_MAPPINGS` works both bound to a button and
    on a line of its own.

  Of everything JSM can express, only `MOUSE_RING` and `HYBRID_AIM` don't run,
  and their lines say why. Any line the patch can't deliver says so and gives a
  reason you can act on: an output that needs a virtual pad downstream, a button
  the wired pad doesn't report, a key the keyboard sink can't send. The module
  takes over from the pad only what it actually runs. JSM's gyro calibration,
  whitelisting, autoload and profiles stay with FlexInput. The Auto-Map
  Combiner now lists conflicts against a JSM Config node, and against Audio
  Stream Haptics and both network nodes, which it had missed.

- **JSM Config: the JSM_custom_curve fork's gyro features.** Configs written for
  [evan1mclean's fork](https://github.com/evan1mclean/JSM_custom_curve) run too:
  the five `ACCEL_CURVE` shapes (Natural, Power, Quadratic, Sigmoid, Jump),
  decay smoothing, the one-euro filter, `GYRO_ANGLE_SNAP` and its eased variant,
  the deceleration brake, and the `YAW_PLUS_ROLL` gyro space with
  `ROLL_CONTRIBUTION`. They run in the fork's own pipeline order. Each line
  that uses one says it comes from the fork, since such a config won't load in
  stock JSM. `MISC1`-`MISC6` map to the pad's misc buttons. `IGNORE_GYRO_DEVICES`
  and `TELEMETRY_*` are ignored, each with its reason on the line. One change
  from the fork: its eased snap speeds up the remaining axis right at the edge
  of the snap zone, so here both axes blend along the same curve instead.

- **JSM Config: tune a config with faders and a live sensitivity curve.** The
  **Tune** toggle in the header adds two things under the diagnostics. The
  first is the sensitivity curve the config describes, drawn as the fork's GUI
  draws it: a solid line for sensitivity, a dashed one for camera speed, and a
  dot at the pad's current turn speed. The second is a fader for every numeric
  setting in the config. Both work on the text: a fader rewrites only the
  number on its own line, so spacing and comments stay as they were. The curve
  includes `GYRO_CUTOFF_SPEED`'s deadzone. A Log ⟷ Exp row stretches the speed
  axis so the slow end and the noise floor become visible; double-click it to
  go back to linear. A dropdown places the fader strip below, above, left or
  right of the editor.
  The editor, the curve and each fader can be pinned to the config overlay on
  their own. A pinned fader finds its setting by name and takes the Knob
  module's shape: horizontal when wide, vertical when tall, rotary when square.
  Pinned JSM elements take their colours from the layout inspector. The editor
  also warns in three cases: a `GYRO_SENS` line that flattens a
  `MIN_`/`MAX_GYRO_SENS` ramp, a curve that ignores `MAX_GYRO_THRESHOLD`, and a
  config that sets both `REAL_WORLD_CALIBRATION` and `IN_GAME_SENS`, since a
  calibration measured in-game already includes the in-game sensitivity.

- **JSM Config: the input you're tuning reaches the game.** While a setting is
  focused in the config overlay, the one input it governs reaches the game and
  nothing else does. That's the gyro for a gyro setting, the stick for a stick
  setting, and whatever drives a virtual stick for an output setting. You can
  feel a sensitivity change as you make it. A left-stick setting is adjusted
  with the right stick, so you never aim and tune with the same thumb.

- **JSM Config: a command list.** Right-click the editor and choose
  **Commands…** to see every setting, command and button the module knows. The
  list is grouped and filterable. Each entry says what the module actually does
  with it and carries JoyShockMapper's own description from its `HELP` text.
  Buttons the connected pad lacks are listed but marked, since configs are often
  shared between controllers. A pick goes in at the cursor, with a `?` slot for
  its value.

- **JSM Config: edit the whole config from a gamepad.** The editor pin is a nav
  target with two panes, the config text and the tune faders. LB/RB switch
  panes and LT/RT walk the config tabs.
  - **Text pane**: the cursor moves by whole tokens, up/down by line and
    left/right by token. West lists what can legally go at the cursor. North
    opens the KB/M board, which inserts the name JSM binds a key by, or types
    characters in a comment. On the board, West latches caps. Its gamepad
    cluster names a pad button according to which side of the `=` it lands on
    (`S` on the left, `X_A` on the right).
  - **Chords (hold South)**: West deletes the token under the cursor.
    Left/right opens an empty `?` slot beside it. Up/down opens a line, or
    removes an empty one. The left stick steps a number by an amount that fits
    the setting.
  - **Tune pane**: the dpad walks the faders, the stick edits, and West toggles
    fine steps. North restores the value the setting had before this tuning
    pass.

  The editor and the fader strip scroll to follow the selection.

- **JSM Config: bind FlexInput's own targets with `@`.** `S = @Reload` binds a
  Macro Output port, and `N = @"Weapon wheel — Show"` binds a Virtual Menu
  entry, both by name. If a name doesn't match anything in the patch, the line
  says so. `@` has no meaning in JSM's grammar, so this doesn't conflict with
  anything JSM accepts.

- **A factory preset in JSM style.** Easy mode gains **Generic JSM-style
  setup**, a general-purpose layout built around a JSM Config node, so a JSM
  config can be used without building the patch by hand.

- **The gyro calibration scope reads in degrees per second.** Its peak readout
  showed normalized units ("peak ±0.003"), which tell you nothing about whether
  a spike would visibly throw your aim. It now reads "peak ±5.60 °/s". The side
  rails and the noise-floor deadzone readout use the same unit, and the number
  of decimals scales with the size of the value.

- **Device inlets show what is driving them.** On an output device node, an
  input pin fed by the Auto-Map bus now labels itself in the bus's orange, and
  one you have wired by hand brightens to plain white-grey — so a glance at the
  node says which pins the bus covers, which you took over with a wire, and
  which nothing drives. A hand wire always wins, matching the engine (a direct
  wire overrides Auto-Map for that pin), so the orange drops the moment you
  connect one. Auto-mapped inlets also light up under signal now, the same as
  wired ones: previously only a wire could make an inlet glow, so an entire pad
  driven off the bus sat visually dead while it was routing everything.

- **Feedback Control can override the game's feedback.** A new **Override game
  feedback** toggle in its header makes each kind of feedback it has wired
  replace the game's rather than add to it: rumble, light bar, player LED, mic
  LED, or either trigger. Kinds it hasn't wired stay with the game.

### Changed

- **Remapper: in-order chords work as mode shifts.** In an "in order" chord, the
  earlier inputs are modifiers and the last input is the trigger. The modifiers
  keep working as normal until the trigger completes the chord, and then the
  chord takes all its inputs. If you back out of the chord, modifiers you're
  still holding go back to the game rather than being released. Pressing the
  trigger before the modifier is ordinary input, so Y then LB is just Y + LB.
  Normal press mode no longer waits out the time gap before starting a chord.
  - **Hold, Normal and Long modes**: once the chord fires, its output stays on
    while the trigger is held, even after the modifiers are released.
  - **Short and Double modes**: Turbo decides what the time gap measures. With
    Turbo on, the whole chord must finish within the gap. With it off, only the
    trigger is timed, so a modifier can be held for as long as you like.
  - Hold and Turbo have tooltips on in-order cards, and Turbo can be reached
    with gamepad nav there.

- **Left and right keyboard modifiers are different keys.** `LSHIFT`, `RCONTROL`
  and the other sided modifiers now reach Windows as the side they name, on
  both the HIDMaestro keyboard and the enigo fallback. They used to arrive as a
  generic modifier. A plain Shift, Ctrl or Alt is still the left one.

### Fixed

- **Audio Stream Haptics replaces the game's rumble instead of adding to it.**
  Its Rumble mix slider looked for the game's rumble on the forward AutoMap bus,
  where rumble never travels, so the slider always read zero game rumble. The
  game's rumble also reached the pad directly, with the module's output added on
  top. At the gate end the pad rumbled whenever the game did, and at the replace
  end the game's rumble and the audio played together. Audio Stream Haptics now
  takes over the pad's rumble, and its slider follows the game's actual rumble.
  That works behind an AutoMap Selector, on a Network Receive, and on the
  sender's pad for a network peer. Feedback now resolves in layers: a direct
  wire first, then a module that overrides a kind of feedback, then the game's
  own. Values in Add mode stack on top.

- **The outlier spike filter can reject spikes on a quiet pad.** Its threshold
  was built on a fixed noise floor, so on a quiet pad a real spike sat below the
  bar even at 100%, and no slider setting could make it fire. Each axis now
  measures its own device's noise, and the sensitivity means a multiple of that
  noise, from 24× at 0% to 3× at 100%. A new per-device **window** control
  (3 / 5 / 7) sets the longest burst the filter can repair. The default is 3,
  so latency is unchanged. The filter also works for SDL and Joy-Con 2 pads
  now; it did nothing for either before.

- **Deleting a sub-patch output port no longer breaks its other outputs.** The
  remaining outlets kept their old numbers while the outer pins were
  renumbered, so an output could resolve to nothing even though everything
  inside the sub-patch still worked. That silenced the mouse and pad outputs,
  and also stopped HidHide from hiding the physical pad behind them. Ports are
  renumbered on load, so existing patches and presets are repaired without
  being opened.

- **The KB/M picker's apostrophe key works**, and so do digit keys on the
  enigo keyboard fallback. The apostrophe cell was sending a key name neither
  keyboard recognized, and the fallback dropped every non-letter single-key
  name.

- **A Switch pad's Capture button can be bound.** JSM's `CAPTURE` reads the
  touchpad click on PlayStation pads and Capture/Share on everything else, and
  the JSM Config module now does the same.

- **Sub-patch presets now keep their overlay decorations.** Saving a sub-patch
  to `.fxsp` carried only its pinned widgets, so boxes, labels and other
  decorations laid out on the info and config overlays were stripped from the
  preset, and pins anchored to one of them landed in the wrong place once
  loaded. A decoration now travels with the sub-patch it is anchor-linked to,
  and on a tab with a single sub-patch every unlinked decoration goes with it
  too (the Easy-mode case); paint order and anchor links are kept, and link ids
  that clash with ones already on the tab are renumbered on load. Loading a
  different preset replaces the previous preset's decorations along with its
  pins. The Advanced-mode **Save…** buttons (node header and sub-patch editor)
  now bake the tab's live overlays too, instead of writing whatever the node
  stored at its last load. A preset saved before this fix can't recover its
  decorations; re-save it from a tab that still shows them.

- **Sub-patch presets re-anchor their overlays on another screen size.** Overlay
  positions are stored at the size the layout was edited at, but a `.fxsp` never
  recorded that size, so a preset loaded into a tab without one (or with a
  different one) couldn't re-anchor: right- and bottom-anchored pins and
  decorations stayed where they were authored relative to the top-left, as if the
  whole layout had just shrunk or grown. Presets now record the size alongside
  their overlay items; on load they're re-anchored into the tab's layout size,
  and a tab without one adopts the preset's. Presets saved before this fix still
  load as before — re-save them to include the size.

- **Overlay anchors keep their offset as a percentage.** An element anchored to
  a side kept a fixed distance from that edge in UI points, so on a wider or
  narrower screen it drifted relative to the layout around it. The anchored
  edge (or centre) now keeps its offset as a percentage of the screen — or of
  the target element, when anchored to one — measured from its own side: a
  widget 5% in from the right edge stays 5% in on any resolution or aspect
  ratio. Size is unchanged unless Stretch is on.

- **Pinned widgets no longer flicker between two sizes.** A pinned row measures
  its content to pick a text scale, and two things could keep that from ever
  settling. The same element pinned both in a sub-patch body and on an overlay
  shared one measurement, so the main window and the overlay — different frame
  sizes, and on another monitor a different DPI — overwrote each other every
  frame. And rows whose content reflows with the scale (the RWS calibration
  widget's wrapping guide text, for one) measured differently at each scale,
  flipping back and forth; snapping or re-anchoring a frame onto such a size made
  it permanent. Measurements are now kept per window, and a measurement that
  keeps alternating settles on the size where every layout fits.

## [0.14.0] - 2026-09-16

### Added

- **A factory preset with calibrated gyro aim.** Easy mode gains
  **General purpose preset with RWS**, a general-purpose layout whose gyro
  aiming runs through RWS Aim, so the camera turn can be calibrated to match a
  physical rotation 1:1 instead of tuned by feel.

- **RWS Aim: Mouse Scale in dots per 360°.** A header toggle switches the Mouse
  Scale readings between dots per degree and dots per 360° turn — the unit Steam
  Input and sensitivity databases use — everywhere the value appears: the body,
  pinned widgets, the ruler's value box, auto-cal results and gamepad stepping
  (100 dots, fine 10). Display only: the stored value and `.fxrws` presets are
  unchanged. Auto-cal also tips that, without a known value, calibrating at a low
  in-game sensitivity usually gives finer aim steps.

- **Remapper: chords that care about order, and a Sequence mode.** Clicking a
  card's `in →` pill switches it to **in order**, so A then B is a different card
  from B then A (the inputs join with › instead of +). While such a card waits
  for the rest of its chord, the inputs it has matched are held back from the
  rest of the node for up to the time gap, and a matched ordered card outranks a
  plain card over the same inputs, which becomes the fallback for the wrong
  order. The new **Sequence** mode fires on inputs pressed one after another,
  each within the time gap of the previous; earlier steps may already be
  released, and the card stays on while the last step is held. On a card with a
  single stick direction or trigger it times the move instead: leave zero and
  reach the threshold inside the gap.

### Changed

- **RWS Aim: a more compact body.** The calibrated constants share a row
  (**Mouse Scale** | Stick °/s), as do RWS | V/H — each still pins on its own.
  Auto-cal now sits above the ruler, with its guide and gamepad hints on rows of
  their own instead of stretching the module wide. The Mouse output is now
  labelled **Mouse Move (XY)**; saved patches are renamed on load, wires intact.

### Removed

- **The Joy-Con 2 experiment switches.** The investigation they served has
  concluded, so the protocol probing is gone along with its `FLEXINPUT_JC2_*`
  environment variables (added in 0.13.8), raw capture and frame dumps. Joy-Con 2
  now initialises with exactly the working recipe. This wasn't free to keep: a
  connect held the shared radio for over half a second of probes, during which a
  Bluetooth Classic controller on the same dongle couldn't be heard. The log also
  stops recording every advertisement the scan hears, and a refused scan start
  backs off for 5 s instead of retrying five times a second.

### Fixed

- **A paired Switch Pro reconnects over the Bluetooth dongle straight away.**
  Reconnecting took several tries and succeeded by chance: the dongle listened
  for incoming calls under 1% of the time, and a controller's call could be
  thrown away while the radio was busy or pushed out of the queue by Joy-Con 2
  scan traffic. When the call did get through, the controller still failed to
  connect about one time in three, because a question many Bluetooth stacks ask
  before opening a channel went unanswered. After such a failure the controller
  was left half-connected and had to be switched off and on to try again; a
  failed setup now closes the link so it can call straight back.

- **Bluetooth Classic input no longer stalls every two seconds.** The title-bar
  Bluetooth button checked for adapters by opening each one every two seconds —
  including the adapter streaming a controller, which interrupted the link. Input
  went stale in short bursts: flat lines in the gyro calibration trace, stick
  movement staggering at the same rhythm. The button now knows an adapter is in
  use without touching it.

- **Remapper: Short, Long and Double cards no longer swallow the presses they
  don't fire on.** A Short card ate long presses, a Long card ate taps and a
  Double card ate single taps. They now hold the input back only while deciding:
  if the card fires, the input is consumed; otherwise it comes back — live if
  still held, or a finished tap replayed at its original length. A held-back
  stick direction is capped where it crossed the threshold rather than zeroed.

- **Remapper: swapping the sticks with analog cards works when only one stick
  moves.** With one card mapping the left stick to the right and another the
  reverse, moving a single stick drove both, because a card only suppressed its
  source stick when every one of its directions was deflected at once.

## [0.13.8] - 2026-09-14

### Added

- **Third-party licences, in the app.** Settings → Credits gains a
  **Third-party licenses** button opening a viewer with the full licence text of
  everything FlexInput redistributes — linked-in crates (including SDL3, which is
  built from source and linked statically), the vendored HIDMaestro driver
  package, and the bundled models and icon sets. Texts are embedded verbatim from
  `licenses/` and from the licence files the vendored dependencies already ship,
  so a missing one is a build error rather than a silently dropped notice.

- **Resolution- and aspect-independent overlays.** Info- and config-overlay
  elements now re-anchor to the screen instead of living at fixed pixels, so a
  layout authored at one resolution holds up on another display or aspect ratio.
  Each element — module pins and decorations alike — carries a per-axis anchor
  picked from a 3×3 zone grid (corner / edge / centre) plus **independent
  Stretch X/Y** toggles that scale that dimension proportionally to keep the same
  relative width/height; `Auto` derives both point and stretch from where the
  element sits. An element can also be **anchored to another element**, so a box,
  its label and its icons travel and stretch together as a group (with a visible
  link guide, a selecting-target mode, and a pivot marker on the anchor point in
  edit mode). The overlay snap grid is now a zone-aligned percentage of the
  viewport rather than pixels.

- **RWS Aim: stick-aim, V/H bias, and measure-based calibration.** The stick
  wired to the Flick input can now drive BOTH the Mouse and Stick outputs as a
  rate aim with its own RWS multiplier (inside the flick deadzone when Flick is
  on, full range when off). A per-source **V/H sensitivity bias** scales the
  vertical axis relative to the calibrated horizontal, separately for the gyro
  and stick sources. And a new **measure-based auto-calibration** calibrates by
  turning the camera a known amount instead of eyeballing the ruler: **↕180°**
  (aim down → up, horizontal blocked) or **↔360°** (one full turn, vertical
  blocked). You pick which output to calibrate — **Mouse** sets Scale, **Stick**
  sets Stick °/s — and only that output drives the game during the sweep, so
  patches that wire both behind selectors calibrate correctly. The rotation is
  measured in the engine with its sign, so turning back after an overshoot
  subtracts; the result shows old → new (or why nothing changed), and a Stick
  sweep that maxed out the stick is refused. Fully gamepad-operable from the
  config overlay (◄► method, ▲▼ output, A start/finish, B cancel — A and B work
  however the sweep was started and are withheld from the game while it runs),
  since the mouse is busy driving the game — with an optional **snapshot comparison** that
  freezes the game frame behind the overlay (captured so our own overlay is
  excluded) and shows its left half at 70% as an alignment reference for the
  360° turn.

- **RWS Aim presets.** Save/Load in the module header stores the full aim feel —
  Scale, RWS, Stick °/s, V/H bias, flick and stick-aim settings, suppression —
  as a `.fxrws` file (with the derived counts-per-360 for reference), so a
  game's calibration can be recalled instead of redone.

- **The Bluetooth panel names an adapter that can never work.** Some chips only
  answer HCI after their vendor driver uploads firmware — Broadcom and Cypress
  patchram parts, Intel `ibt-*` parts — and binding the adapter to WinUSB is
  exactly what stops that driver loading. Such an adapter used to appear idle and
  healthy while nothing could talk to it, sending the user looking for a
  configuration mistake that didn't exist; it now shows in red with the reason,
  ahead of every other state. The reason is recorded when a transport actually
  fails (probing for it would reset a radio mid-conversation) and cleared on success.

- **Joy-Con 2 experiment switches, for testing on other hardware.** Environment
  variables select alternative init paths and extra capture — among them
  `FLEXINPUT_JC2_MODE`, `…_FEATURES`, `…_DISCOVER`, `…_MOUSE` and
  `FLEXINPUT_JC2_CAPTURE`, documented in `docs/BLUETOOTH_TRANSPORTS.md`. An experiment run never falls back
  to the Windows Bluetooth stack, because that produces a log indistinguishable
  from a healthy session. Defaults are unchanged.

### Changed

- **HIDMaestro updated from v1.3.17 to v1.7.3.** Both driver packages are now the
  upstream release, unmodified: the XInput companion is no longer FlexInput's own
  rebuild. That rebuild existed to add `PollIntervalMs`, a configurable timer for
  how often the companion answers Windows.Gaming.Input / GameInput reads — the
  stock companion answered on a fixed 8 ms timer, capping them at 125 Hz with up
  to 8 ms of added delay. v1.7.3 replaces the timer with an input doorbell:
  FlexInput signals it with every frame, and the pending read completes when the
  frame arrives, at whatever rate the I/O loop writes and with no timer phase
  delay. The polling-rate setting now reaches existing virtual Xbox 360 pads live
  rather than only at creation. Plain `XInputGetState` reads were never timer-bound
  and are unaffected. The release also fixes a driver race that could hand a
  reader the previous frame.
- **Driver updates now reach existing installs.** Nothing used to replace an
  installed driver, so a newer vendored HIDMaestro would never have been used on a
  machine that already had one. On startup the helper now compares each installed
  package's `DriverVer` with the vendored INF's and reinstalls on a mismatch,
  through the same once-only path as the per-machine re-signing below: device
  nodes are cleared (waiting until they're gone), the packages replaced, and
  virtual devices recreated. Existing 1.3.17 installs upgrade this way on first
  launch.

- **More room for two controllers on one Bluetooth dongle.** Each LE link now
  requests a 3.75 ms connection event instead of the shortest possible one. A
  single link already held 200 Hz, but a second controller cost one of the two
  about a fifth of its reports. The stack also requests the LE 2M PHY.

- **Joy-Con 2 gyro is steadier at rest.** Its rate is still derived from the
  controller's fused heading, and differencing that report to report got noisier
  as the link got faster: about 3 °/s of jitter with the pad lying on a table. The
  rate is now averaged over 25 ms of wall time, which adds about 12 ms of delay. A
  real angular-rate stream would make this unnecessary, but on the Mobapad M12-S
  the channel that enables it accepts commands and never answers them, across every
  variation tried. Retail Joy-Con 2 hardware is untested there and may differ.

- **Joy-Con 2 diagnostic logs are opt-in in release builds, and moved to
  `%APPDATA%\FlexInput\logs`.** `jc2-dongle.log`, `jc2-drift.log` and the rest were
  written beside the executable, where an installed app can't write, and grew for
  the whole session. They were also written on the controller's transport thread
  with a flush per line, which could freeze input for seconds when the file sat
  in a synced folder. They now go through a background writer, rotate at 5 MB
  keeping one previous generation, and in a release build open only when their
  environment variable is set (`FLEXINPUT_JC2_LOG=on`, or a path). Debug builds
  log as before. The helper's `flexinput-hidmaestro.log` moved to the same folder
  and is still always written.

### Removed

- **RWS Aim auto-spin calibration and the Gyro/Stick input selector.** The old
  method that spun the camera at a fixed rate is gone in favour of the measure
  calibration above, along with the header input-mode selector it needed; the
  module's rotation input is always a gyro rate. Stick °/s now has its own
  pinnable row, and the pinned V/H bias row is interactive.

### Fixed

- **Curve bends stay on their segment when dots are added or removed.** Each
  segment's bend was stored by position and never re-indexed, so removing a dot
  slid every later bend onto the segment to its left, and adding one slid them
  right. Removing a dot now clears only the bends of the two segments that met at
  it; adding a dot inside a bent segment splits the bend so the curve keeps its
  shape. Covers the Response Curve, Vec and Two-way curves, Vec Reshape's gain
  curve, the Envelope, and gamepad dot editing.

- **The config overlay no longer takes the game's focus.** Hovering a pin used
  to activate the overlay window — including a game's hidden cursor parked over
  a pin when the overlay was summoned, or a mouse output sweeping the cursor
  across one — so a game that only reads input while focused went deaf until the
  overlay was re-summoned. Hover no longer activates it; after a click it hands
  foreground back to the game once the cursor leaves the pins; and while a
  calibration sweep runs or a gamepad is editing a pin, the overlay ignores the
  mouse entirely (fully click-through) so the game keeps it.

- **An incompatible tab no longer wipes the whole workspace.** `workspace.json`
  (and the Save/Load Workspace files and the crash-recovery snapshot) used to be
  deserialized in one shot, so a single tab carrying a field from a different
  schema version failed the *entire* load — the app started empty and the autosave
  then overwrote everything with no backup. Loading is now per-tab resilient: a
  tab that no longer fits the schema is **blanked** (its slot, title and bindings
  kept, title marked "(recovered)") while every other tab loads normally, and the
  original bytes are copied to a timestamped `.corrupt-*.bak` sibling before
  anything can overwrite them.

- **Config-overlay selection glow tracks re-anchored pins.** The active-pin focus
  ring was drawn from the raw authored rect while the widget painted at its
  re-anchored position, so on a different resolution the glow sat away from the
  pin until an edit-mode round-trip realigned them; hit-testing, passthrough, nav
  targets and the ring now all use the resolved rect.

- **HIDMaestro's MIT licence now accompanies its binaries.** The signed driver
  package under `crates/hidmaestro/driver` was vendored and redistributed without
  the licence text MIT requires travel with it; the notice is now reproduced at
  `crates/hidmaestro/driver/LICENSE` and shown in the in-app viewer.

- **Any WinUSB-bound Bluetooth adapter works, not only the one FlexInput was
  developed on.** The Joy-Con 2 transport opened a hard-coded Realtek `0bda:a728`
  without consulting discovery, and the Classic transport fell back to it, so on
  any other machine FlexInput reported "no usable dongle" while a perfectly good
  adapter sat beside it. Adapters are now found by USB class; with two plugged in,
  both transports share whichever one is already open.

- **A switched-off Switch Pro froze connected Joy-Cons for two seconds in every
  twenty.** Paging a paired pad that wasn't there held the shared radio
  exclusively, so every other link on it went unserviced. The Classic transport
  now stands aside whenever the radio has carried traffic in the last half second.

- **Switch Pro sticks over Bluetooth Classic use the controller's own
  calibration.** They were normalised against a nominal range, so a stick
  saturated before reaching the diagonals (a square circularity plot), and a
  stick recalibrated on a Switch reached further one way than the other. The pad's
  factory and user calibration are now read over the link, with the user
  calibration taking precedence.

- **Retail Joy-Con 2 calibration was impossible, and every Joy-Con 2 inherited one
  grip's gyro offset.** Retail controllers interleave a 40-byte block that isn't
  motion data, and it was decoded as motion: on a pad lying still the
  accelerometer read 6–11 g every other frame, so stillness never registered and
  calibration, baseline capture and gyro-bias learning could never start. Only
  blocks of the expected length are decoded now, and an unreadable frame no longer
  counts as movement. Separately, the resting gyro offset measured on one Mobapad
  M12-S grip was applied to every Joy-Con 2 — up to 0.41 °/s of injected bias on
  any other unit. An uncalibrated controller now starts from zero.

- **3D orientation was scrambled on every pad except Joy-Con 2.** DualSense, DS4,
  Switch Pro and XInput pads take their orientation from the Gyro 3DOF module,
  which published it in the renderer's frame while the viewer converted as if it
  were canonical — so yaw drew as pitch, pitch as roll, and roll as yaw. Every
  orientation signal on a pin is now canonical, converted once by the renderer. A
  pinned 3D view, which applied no conversion at all, now agrees with its node.

- **Gamepad navigation no longer leaks through mapping Learn captures.** While
  Learn was armed on a Remapper, Map Action or 3DOF-to-2D Lean card, the chord
  being demonstrated still switched tabs, opened Alt+Tab or the preset list, ran
  undo/redo and moved the cursor. An armed capture now holds navigation off (the
  hold expires on its own if the capture goes stale), Touch Zones' gamepad learn
  uses the same hold, and Remapper's Stop disarms the capture.

### Security

- **The HIDMaestro driver is now signed on each machine, instead of trusting a
  certificate shared by every install.** FlexInput used to ship the driver's
  catalogs pre-signed by two self-signed build-machine certificates
  (`CN=HIDMaestroTestCert`, `CN=FlexInput HIDMaestro Driver`) and add both to
  `Root` and `TrustedPublisher` everywhere it installed — a single trust anchor
  common to all users, whose private key sat on whichever machine built the
  package. The elevated helper now creates a self-signed code-signing
  certificate per machine (`CN=FlexInput Local Driver Signing`) on a
  non-exportable RSA-3072 key, signs the driver binaries, builds the catalogs,
  and signs those before installing. A machine only ever trusts a key that was
  generated on it and can't leave it. Everything uses in-box Windows components;
  no SDK tooling ships (SignTool isn't redistributable, and Inf2Cat is WDK-only).
  The vendored `.cat` and `.cer` files are gone from the repository.
- **Existing installs are re-signed automatically, once.** On the first helper
  start after updating, an install still carrying the old signature is removed
  and reinstalled per-machine-signed — so virtual devices, including persisted
  ones, are recreated that one time — and the two legacy certificates are
  withdrawn from `Root` and `TrustedPublisher` by exact thumbprint. A legacy
  certificate whose private key is present on the machine is left in place. If
  re-signing keeps failing it stops after three attempts rather than recreating
  devices on every launch; **Reinstall drivers** re-signs on demand.
- **Driver staging moved out of the user's temp folder.** The package is now
  staged in a randomly named directory under `%windir%\Temp` that only
  Administrators and SYSTEM can write to, created with that ACL in place. Signing
  on the machine made the old location a local privilege escalation risk: an
  unelevated process could have swapped a driver binary before it was
  catalogued. `pnputil` and the staging path are also resolved through the OS
  rather than the `%SystemRoot%` environment variable.
- **Uninstall drivers now withdraws FlexInput's certificate trust too**, deleting
  the per-machine certificate and its key, where it previously left the signer
  certificates trusted.

## [0.13.5] - 2026-08-23

**Joy-Con 2 support — by way of an entire Bluetooth host stack of FlexInput's
own.** Switch 2 controllers are BLE devices that implement no standard profiles:
no HID-over-GATT, so Windows binds no driver and gilrs, SDL and hidapi never see
them at all. Everything is a vendor GATT service plus a command protocol. Worse,
Windows reclaims unpaired BLE links on a ~30 second timer that nothing available
to a GATT client prevents, and it cannot bond with these controllers either
(their legacy pairing uses a non-zero TK that WinRT has no way to supply). So
FlexInput now ships `crates/btle`: an independent Bluetooth host stack — LE
**and** Classic — driving a dedicated USB dongle over WinUSB, bypassing the OS
stack entirely. On that path a Joy-Con 2 holds a link indefinitely, and a Switch
Pro can be paired over Bluetooth Classic on the same radio at the same time.

### Added

- **Joy-Con 2 controllers** (`jc2:` devices), left and right halves, each a full
  FlexInput device with its own layout, calibration and 3D model. Three
  transports, all surfaced identically so only the connection differs:
  - **Dongle (preferred)** — FlexInput's own BLE stack over a WinUSB-bound USB
    dongle. Holds a link indefinitely at up to 200 Hz, connects **both** halves,
    and reaches the left half, which never enumerates over the USB charging grip
    at all. One thread owns the dongle and demultiplexes every link on it by
    connection handle. Override the device with `FLEXINPUT_JC2_DONGLE=vid:pid`.
  - **USB** — over the charging grip.
  - **Windows Bluetooth** — works, but subject to the ~30 s reclaim above.
- **FlexInput's own Bluetooth stack** (`crates/btle`) — HCI over WinUSB:
  - **LE**: scanning, `LE_Create_Connection`, ACL / L2CAP / ATT framing, MTU
    negotiation, and `HCI_LE_Enable_Encryption` from an out-of-band LTK with no
    SMP at all — the capability the crate exists for, and the one WinRT exposes
    no API for.
  - **BR/EDR (Bluetooth Classic)**: inquiry, paging, Secure Simple Pairing,
    L2CAP connection-oriented channels, and a keystore for the bonds.
  - **One radio, both transports.** A dual-mode adapter carries Classic and LE
    over a single HCI transport, but WinUSB grants an interface to one claimant —
    so there is now one reader, a router thread that broadcasts, and a lease that
    transports take for request/response conversations.
- **Bluetooth Classic gamepads on the dongle.** A Switch Pro paired to the dongle
  appears as an ordinary FlexInput device while Joy-Con 2 controllers stay
  connected on the same radio.
- **Bluetooth panel** — a Bluetooth button appears next to the logo *only* when a
  WinUSB-bound dongle is actually present. The panel lists adapters and paired
  controllers by manufacturer and model rather than by address, with a button to
  pair a new one. Adapters without the WinUSB driver are not listed at all, since
  there is nothing the app can do with them.
  - Adapter status says what it means: **active** when FlexInput is using it,
    **idle** when it is free, **held** when another program has it.
  - **Pairing no longer skips controllers it already knows** — the pad most in
    need of re-pairing is the one whose stored key has gone stale. Unpaired pads
    simply outrank paired ones.
  - The **key store location is a setting**, so pointing it at a cloud-synced
    folder carries the bond to every machine the dongle travels to.
- **Joy-Con 2 motion.** The accelerometer was located from hardware captures
  (i16 followed by two padding bytes on a 4-byte stride, 4096 LSB = 1 g) and is
  pinned by regression tests — the published layout for reports 0x07/0x08 is
  simply wrong over BLE, and the left half's report sits one byte earlier than the
  right's. Rotation comes from the controller's **own integrated motion**,
  differenced back into a rate; on hardware that is the difference between motion
  controls that are unusable and ones that can drive a cursor in fast circles.
  - Timing runs off the **device's own clock** carried in the report, not
    `Instant::now()` — BLE batches notifications, so host-side timing jitter was
    multiplicative: the harder the controller was swung, the more the rate
    zig-zagged.
  - Wrap discontinuities are rejected above 45° in a single report, while a
    full-scale 2000 °/s flick survives untouched.
  - Resting-drift compensation is anchored rather than averaged (a lagging EMA
    settles at a constant offset against sustained rotation, so it fought slow
    pans and then pulled them back), and its settle time is in seconds rather than
    samples, so it means the same thing at every polling rate.
  - Separate field and orientation gains, because yaw needs correcting for
    orientation tracking and not on the pin — one constant could only fix either
    by breaking the other.
- **Multi-device Easy mode.** A preset now accepts **one input device per AutoMap
  inlet** its sub-patch declares — so a multi-inlet preset takes several
  controllers, each keeping its own port, and a Remapper reading inlet 2 simply
  knows it is player 2. Devices are never merged onto one port, which would leak
  "which device did this come from" into every downstream curve and gate. The port
  is stored on the source node, so it survives save/reload and node reordering.
  Single-inlet presets behave exactly as before.
- **Orientation baseline calibration** for devices that report absolute
  orientation. A Joy-Con 2's published pose is measured against the world — yaw is
  magnetic north — which is not what a patch wants. Calibration captures the pose
  flat and removes it, so holding the device as it was when calibrated reads as
  identity. Uncalibrated devices pass their world pose through untouched.

### Changed

- **A pad on the dongle is now an ordinary device.** The backend prefix gate had
  grown a third backend and been updated for two, so Classic pads reached the
  canvas with no settings and no calibration — the same class of bug as the `sdl:`
  prefix before it, now covered by a test with one line per backend.
- Joy-Con 2 **pairing writes controller flash exactly once**, at first pairing.
  `0x03/0x09` is "Store Pairing Info" — a flash write into the same two-slot table
  that holds the console's entry — and it had been going out on every connect,
  including every button-press wake. Reconnects now re-send only `0x03/0x07`.
- The Joy-Con 2 link is requested at the **5 ms interval the console itself uses**,
  falling back to the 7.5 ms spec minimum if the dongle refuses. One input report
  arrives per connection event, so the interval *is* the report rate: 200 Hz
  instead of 66 Hz.

### Fixed

- **Config Overlay: live widgets on a gyro path stayed frozen while editing.** The
  overlay's selective input-suppression passes through only the physical pins the
  tweaked control depends on, tracing the control's node upstream to its source.
  Two gaps left the gyro blocked — so the RWS Aim calibration ruler/room (and any
  Response Curve on the same path) wouldn't animate:
  - The upstream tracer followed each node's *first* input, but a **Selector**'s
    input 0 is its *select* control, not the data — so the walk chased the
    dropdown/switch instead of the routed source. It now follows the **active data
    branch** through `module.selector` (the currently-selected input) and
    `module.split` (the data input), reaching whichever physical source is live.
  - **RWS Aim** is driven by its Rotation input, but `scale` only affects the Mouse
    output — so with only the Stick output wired, the fallback (downstream) resolver
    found nothing and blocked the whole device. RWS now always passes its Rotation
    (IMU) input through so the calibration widget animates regardless of which
    output is used.
- **HidHide masked the wired Joy-Con from FlexInput itself.** Over USB the pad
  *does* get a HID node and arrives as an `sdl:` device, so it sailed past the
  `jc2:` prefix gate, got cloaked, and then opened and streamed nothing. It is
  excluded by controller kind now, since a prefix cannot express "this pad,
  whichever backend surfaced it".
- **Two 3D viewers of the same model drew the same pose.** The instance buffers
  were shared per model rather than per viewer, so both showed whichever pose was
  uploaded last and the second viewer looked broken rather than duplicated.
- **Easy mode's Calibrate opened whichever source node happened to be first**
  rather than the card it was pressed on.
- **Scanning starved an already-connected Joy-Con.** With one half connected, its
  poll rate cycled between ~67 Hz and zero every few seconds, settling only once
  the second half joined — `discover()` was a blocking 2 s scan window on the same
  thread that pumps ACL. Scanning is a state now: the loop keeps draining ACL and
  events throughout and stops the scan as soon as a controller is matched.
- **Both Joy-Con halves reported byte-identical frames.** A stale LE Connection
  Complete from the first controller was still queued when the second connect ran,
  so the second link was handed a handle that already belonged to the first — two
  links onto one stream, which looks entirely healthy until you notice the dumps
  match byte for byte. Pending events are drained before connecting, and a handle
  already in use is rejected and retried.
- **A failed connect left the dongle unable to scan.** A rejected
  `LE_Create_Connection` leaves the controller initiating, and while initiating it
  refuses `LE_Set_Scan_Enable` — so one refused parameter set poisoned every later
  scan. Scanning now cancels any pending initiator first, errors are reported
  instead of swallowed, and a refused connect bails on the Command Status rather
  than spending eighty seconds failing.
- **Bluetooth Classic: six separate faults, each enough on its own to stop a
  bonded controller ever reconnecting**, none of which reported anything useful.
  The accept asked to become master — a role switch this controller never
  completes, killing the link on LMP Response Timeout about ten seconds later,
  *after* authentication and encryption had both succeeded, which made it look
  like a device refusing to open its HID channels. Paging held the radio while the
  pad was calling in, and eager retries had it paging essentially 100% of the time.
  Abandoning a page host-side did not stop the radio paging. Either end may open
  the L2CAP HID channels and the same pad was observed doing it both ways minutes
  apart. `set_scan_enable` never checked its status byte, so a refusal read as
  success. And an event subscriber discarded every ACL packet it stepped over,
  eating the input reports of a controller that had connected perfectly.
- **A link key issued during connect was thrown away.** Re-pairing happens whenever
  the remote asks — which a controller in Sync mode always does — but only the
  pairing button stored the result, so a pad would pair perfectly and then never
  reconnect, its flash and our key file disagreeing. Keys also record the adapter
  that made them, since a key is worthless to any other dongle and the failure is
  otherwise completely silent.
- **The Classic transport deadlocked against itself on the first input report** —
  a non-reentrant mutex locked again inside the insert expression while the first
  guard was still alive — which then blocked `enumerate()` from the UI thread, so
  no device ever appeared either.
- **A truncated vendor HCI event aborted controller init outright.** Realtek
  dongles emit those constantly and this stack decodes none of them, so the dongle
  looked flaky while the link was fine. Truncation still fails for the five codes
  that *are* decoded, where inventing a handle would be worse.
- The WinRT hub's stand-down flag was attached after its worker started, leaving a
  window at each launch where it scanned with no flag — enough for Windows to claim
  a remembered controller. Standing down now also releases pads already held.
- **ACL packets were never put on air.** The packet-boundary flag was `0b10`
  ("first automatically-flushable"), which exists for BR/EDR; an LE-U link has no
  automatic flush and the host must send `0b00`. The dongle accepted the USB write
  and returned success either way, so the failure was silent in the worst possible
  way.
- **Input stayed in stub mode** — report counter incrementing at byte 0, every
  field past the header zero — until the vendor report-rate descriptor is written
  on the input characteristic, the step official software sends second-to-last
  during init.
- **A starved ACL read loop** consumed one packet per iteration while blocking up
  to 10 ms on it, capping the whole process near 90 packets a second shared between
  both links — measured as 60 Hz on one half against 6 Hz on the other. Draining is
  greedy now; two halves at a 5 ms interval need 400 packets a second.

### Internal

- `crates/btle` ships hardware bring-up and diagnostic binaries: `jc2_link`
  (connect, subscribe, init, then report throughput plus which byte offsets have
  ever changed), `jc2_imu` (a guided motion-sweep probe that identifies the
  accelerometer by physics — the one field triple whose vector magnitude holds at
  1 g through every orientation — then searches for gyro axes, with `--save` /
  `--load` so a decoding idea costs seconds against identical captured data
  instead of a fresh 45-second two-controller sweep), plus `bt_classic`,
  `hci_probe` and `jc2_crypt`.
- The gyro search is recorded as a **validated null result**: nothing in the report
  correlates with rotation rate — bytes 8–48, widths 10–21 bits, every bit offset,
  both halves, scored against the angular rate implied by the accelerometer, with
  the reference itself validated before any conclusion was drawn. The Joy-Con 2
  gyro is not a plain packed signed field, which is why the shipped implementation
  differentiates the controller's own integrated orientation instead. A ZYX
  Euler-rate-to-body-rate transform was also removed: 288 hypotheses (Euler in all
  six orders, the rotation vector, the vector part of a quaternion) were scored
  against measured gravity, and the best managed 40.0° against 49.2° for applying
  no rotation at all.
- The Joy-Con 2 attribute table is fully mapped (48 handles, properties read from
  the device), and the standard 0x30 accel/gyro block is parsed for controllers
  that populate it.
- btleplug 0.12 is vendored with a `GattSession.MaintainConnection` patch. It does
  not fix the ~30 s reclaim — nothing does — but it is correct, cheap, and it does
  make Windows re-establish a link it reclaimed.
- Diagnostic logs and IMU captures are gitignored, as is the Bluetooth link-key
  file: a link key is a shared secret between one controller and one dongle, so
  committing it would publish a credential that is useless to anyone else anyway.

## [0.13.3] - 2026-08-11

Three fixes for the same underlying trap: egui's `ctx.data()` and its layer→transform
map are shared by *every* window, while all of FlexInput's hosts (main canvas,
sub-patch editor, and the three overlays) report the same background layer id. Any
state keyed only by node id therefore collided as soon as one node was visible in two
places at once — and the host that painted last won. Plus a D-pad output fix, an
idle-virtual-mouse fix, and an optional sticky HidHide mask.

### Added

- **"Keep hiding through disconnects"** (`hidhide_sticky`, off by default) — the
  HidHide blacklist is rebuilt from the devices enumerated right now, so whenever
  a remapped pad blipped out of enumeration (a Bluetooth gap, or a reconnect that
  arrived already blacklisted and never reached our device list) the target set
  went empty and the pad was **unhidden system-wide** until it came back — windows
  of 3 to 94 seconds in the logs, during which a running game is handed the
  physical pad alongside the virtual one. With the setting on, the mask is kept
  for any pad the patch still wires up, and applied *at* arrival rather than ~2 s
  later. Unmapping the device, turning off "hide originals", or exiting all unhide
  as before.

### Fixed

- **Pinned Remapper cards disappearing or cropping past the widget border.** A
  whole-module pin paints into its own transform layer, keyed by `(layer, node)` —
  identical for the canvas and every overlay. Two hosts showing one node wrote a
  single transform, so one host's cards were painted through the other's, landing
  outside the clip band. Layer and scroll-state keys are now scoped per host
  (viewport + layer + pin).
- **Pinned Remapper clipping at a stale scroll position.** The clip rect was derived
  from the pre-clamp scroll offset while the layer transform used the post-clamp,
  post-scrollbar-drag one, so any frame where the clamp bit — a card expanding, a
  mapping added, the pin resized, the scrollbar dragged — painted the body at one
  offset and clipped it at another. Clip, transform and scrollbar now share one
  offset frozen for the frame, clamped up front against the previous frame's height.
- **Mapping-card drag-to-reorder doing nothing.** The drag's cross-frame state lives
  in `ctx.data()` under the node id alone, so a Remapper open in a sub-patch editor
  *and* pinned elsewhere had both hosts writing it. The non-dragging host stored
  `pointer_y: None`, leaving the insertion target permanently unresolved: no
  insertion line, no commit on release, and the drag lift reverted every frame.
  Reorder state is now scoped per host as well.
- **D-pad directions driven by a mapping never reaching the virtual pad.** The D-pad
  crosses the bus as four direction Bools, `dpad_x`/`dpad_y`, and a `dpad` Vec2, and
  sinks derive all four hat bits from the Vec2 when they have one — so a mapping that
  wrote only the Bool was cancelled by the still-zero pass-through Vec2 landing after
  it (visible as the Bool lighting up on an AutoMap splitter while the pad stayed
  idle). The Remapper now synthesizes the axis and Vec2 forms from the direction
  Bools whenever it drives any of them; directions it doesn't own keep passing
  through, and opposite directions cancel.
- **An idle virtual mouse wrote a zero-delta HID report every tick**, at up to
  1 kHz, for as long as the app was open — the I/O thread calls `reset_outputs()`
  on a bypassed device every tick, and that armed the dirty flag unconditionally.
  Games that pick their glyph set from "which device reported last" then flickered
  between controller and keyboard prompts while the sticks moved, and every flip
  re-ran the game's cursor lock, warping the pointer to screen centre in menus. The
  flag is a true one-shot now: set once at creation so a reclaimed node still gets
  exactly one neutral frame, and never re-armed.

## [0.13.2] - 2026-07-31

Adds the **RWS Aim** module — gyro/stick camera aiming with a physically-grounded,
portable sensitivity you calibrate against an on-screen reference — plus a set of
window/quality-of-life fixes.

### Added

- **RWS Aim module** (`processing.rws`, Processing). Takes a rotation-rate Vec2
  (gyro axes, or a stick treated as a turn rate) and outputs per-tick mouse
  displacement — wire it to the KB/M **Mouse XY (move)** sink — scaled so a
  physical controller rotation maps **1:1** to the in-game camera once calibrated.
  **RWS** is then a plain multiplier on that ground truth. It drives the mouse via
  the displacement pin, which bypasses the device card's mouse-sensitivity, so the
  calibration is portable across presets.
  - **Calibration viewport**, pinnable to the Config Overlay in three views: a
    scrolling **degree ruler**, a perspective **3D cube room** (FOV-matched to
    your game so the on-screen turn rate reads 1:1 when calibrated), or **both**.
    Hit **Calibrate** and the reference spins at a known rate (`cal_speed` rev/s,
    independent of Scale) while the game turns via the output — dial **Scale**
    until the two match. Stop, and the reference follows live input with RWS
    applied, so you can confirm the lock still holds at any speed. The room is
    depth-shaded (bright head-on, dark at grazing corners); background opacity,
    FOV, tick spacing and labels are all adjustable.
  - **Safety:** Calibrate is disabled on the module itself — it takes over your
    real mouse — so it must be pinned to the Config Overlay and run from there
    with a gamepad. A ⚠ on the node explains why.
  - **Right-stick output.** A second `Stick` output emits a right-stick deflection
    (desired turn rate ÷ the game's full-deflection rate, clamped) for stick-aim
    games — wire it to a virtual Right Stick.
  - **Flick stick** on a second input: push past the deadzone to snap the camera to
    the stick's heading (smoothed), hold it out and rotate to track the camera 1:1.
    Flicks are 1:1 (RWS doesn't apply). Tracking is smoothed so a stick that polls
    slower than the eval loop doesn't reach the mouse as pulses; brief input
    dropouts hold the heading instead of dropping/re-firing the flick.
  - **Flick-stick source suppression** (modelled on the Virtual Menu): the stick
    feeding Flick is auto-detected and blocked downstream so it can't leak to its
    default mapping (e.g. the virtual Right Stick), while the module keeps steering
    from it via the pre-block snapshot. Off / Full / In-deadzone (block only past
    the deadzone).
  - Every control is a pinnable, gamepad-editable element; the input-mode dropdown
    and the Calibrate button live in the node header. Gamepad value stepping lands
    on clean numbers (RWS integers / 0.1 fine; FOV whole degrees).
- **Window geometry persistence.** The app restores its previous position, size
  and maximized state on launch (across new versions too), instead of cascading
  down-right each time.
- **Single-instance guard.** Launching a second copy focuses the running window
  rather than starting a conflicting instance (skipped during GPU-recovery
  relaunch so recovery isn't blocked).
- **Wire-drag edge-scroll.** Dragging a wire from an inlet/outlet toward the
  canvas edge auto-pans the view, so you can connect modules that don't fit on
  screen at a usable zoom.

### Fixed

- **Config Overlay stacked-item drag** — with objects stacked, dragging now moves
  the click-cycled *selected* item instead of always grabbing the top surface one.

## [0.13.0] - 2026-07-30

The headline is the **Config Overlay**: summon FlexInput's own controls over a
running game with a gamepad chord, adjust a response curve, a deadzone, or a
whole mapping card with the pad, and feel the change immediately — every other
input stays suppressed so tweaking never leaks into the game. Alongside it: a
full SDL controller backend that can take over every pad, one canonical IMU
frame so gyro behaves identically on every controller, Touch Zones "Touchpad
mode", and four new/reworked Math modules.

### Added

- **Config Overlay** — a transparent, always-on-top, click-through overlay that
  hosts editable module controls over whatever is on screen. Summon it with a
  global keyboard shortcut (default `Ctrl+Shift+C`, re-bindable) or a
  user-assigned gamepad chord that fires even while a game holds focus; dismiss
  with Esc, the Done button, or the same shortcut. Visibility persists across
  restart, like the info overlay.
  - **Pin any widget.** Arm "add element", click a control in the FlexInput
    window (pinnable elements light up amber), and it appears on the overlay.
    Sliders, response curves, toggles, dropdowns and numeric rows are
    interactive there; Touch Zones pads and mapping lists, Remapper / Map
    Action cards and the Virtual Menu field are fully editable; pure displays
    (3D view, scopes, readouts, SVG) pin as static reference. Layout edit mode
    reuses the info overlay's toolbar, snap grid and inspector.
  - **Selective input suppression.** While the overlay is up, physical input is
    blocked at the source so navigating it can't drive the game — except for
    exactly the pins the focused control depends on, which pass through so you
    feel what you are adjusting. The resolver traces the tweaked pin upstream
    to its physical device and narrows to that pin's axis group; a gyro curve
    passes the IMU pins only (the right stick, summed into the same mouse
    delta, stays blocked); a source-like knob with no upstream is traced
    *downstream* through the live selection state to the sinks it modulates and
    back to the physical inputs feeding them, so a gyro↔stick mix bias passes
    only the gyro and the currently routed stick.
  - **Pass-through toggle** (top bar, persisted, OFF by default): input reaches
    the game only while a pin is actually being tweaked, not while merely
    navigating. Turn it on for the always-on behaviour.
  - **Full gamepad navigation**, reusing the Easy-mode nav machinery rather than
    a parallel one — d-pad/left-stick spatial movement, a right-stick cursor
    clamped to the whole monitor, South to enter, value editing on knobs,
    switches and dropdowns, control-point editing on response curves (including
    hold-North bend handles), and RemapScroll into a mapping card. When the
    focused parameter is driven by the *left* stick, the editor swaps to the
    **right** stick so the left one stays free as the passthrough. The
    keyboard/mouse "Special" picker opens in its own always-on-top viewport so
    it is reachable over the game.
  - Icon-based gamepad legend and the Easy-mode selection bloom, so the overlay
    looks and reads like the rest of the app.
  - Config pins exposed from inside a sub-patch **save within that sub-patch**,
    so Easy-mode presets and shared `.fxsp` files can ship built-in overlays.
    The same applies to info-overlay pins.
- **Gamepad shortcut chords, reworked.** Every shortcut (see-through, panic,
  info overlay, config overlay, pin) carries a **press mode** — On press / Long
  press / Double tap — plus a time gap (hold duration, or max inter-tap gap),
  mirroring the remapper card controls. A background watcher is now the single
  engine for all five, so they fire while a game holds focus.
  - **"Only in gamepad navigation" now means by device, not by focus**:
    unchecked, shortcuts fire from any pad; checked, only from a pad currently
    selected for UI navigation. Either way they still work globally.
  - **Single-button shortcuts** are allowed for Guide, Capture and Mic-mute (the
    system buttons games don't use), unless that button is already read by a
    mapping — then a combo is still required. Single-button bindings can't use
    "on press" (it would fire mid-combo) and are nudged to "long press".
  - Assigned chords render as **controller button icons** in Settings, skinned
    to the connected pad, instead of plain text.
  - New **Overlays** settings group, plus a global shortcut (default
    `Ctrl+Shift+E`) that toggles the info overlay's layout-edit mode.
- **SDL controller backend** — a Settings switch, **"Route all pads through
  SDL"** (default off), reads every controller through SDL instead of the native
  gilrs/raw-HID paths, and re-arbitrates live without a restart. SDL pads are now
  first-class:
  - Real identity: the detected controller kind drives the device id
    (`sdl:dualsense:<serial>`), so the node icon, 3D model/skin, pin layout and
    calibration surface all match — a DualSense through SDL exposes its touchpad
    and gyro pins.
  - **Stable ids across reconnect** from the pad's serial number, so a canvas
    node re-attaches to the same physical pad instead of being orphaned.
  - **Lightbar** via `SDL_SetGamepadLED` on the same `lightbar_r/g/b` pins the
    native path uses, pushed only on an actual colour change.
  - **Rumble**, including pads whose layout declares only HD-rumble pins (a
    Switch Pro's per-side amplitudes collapse onto SDL's two motors).
  - Button/pin-name parity with the native layouts, HidHide cloaking, mapped
    feedback routing, digital-trigger handling and per-family button glyphs.
  - Not reachable through SDL, by design: DualSense adaptive-trigger resistance
    and true HD/voice-coil haptics, which need the raw-HID effect payloads the
    native path uses.
- **Touch Zones: Touchpad mode.** A per-node "Touchpad mode" dropdown next to
  mouse speed selects how the relative/absolute centre is applied — **Synced**
  (every card in a zone follows the top analog card, the old behaviour),
  **Per-card** (each analog card uses its own "Rel. center %"), or **Touchpad**
  (the pointer follows the finger's motion like a laptop touchpad). In Touchpad
  mode a stick target becomes a **finger-velocity trackball**: it tilts in the
  direction and speed you move and recentres when the finger stops.
  - **Threshold + response curve on swipe-direction cards.** With a threshold
    set, a swipe card becomes a *held* press gated by the curve-shaped
    deflection in that direction, rather than a one-shot flick; without one, the
    original flick detection is unchanged.
  - Touch Zones mapping cards are now gamepad-navigated **exactly like the
    Remapper's** — response curve (field 4), dot editor (5), threshold (6) and
    the per-card "Rel. center" slider (7), with mode and mouse speed changed by
    up/down instead of LT/RT.
  - The relative-mouse speed multiplier is **per zone**, matching the Touchpad
    mode dropdown beside it (it was node-global while the dropdown was not), and
    touchpad-mode mouse gain is usable out of the box — it was ~50× too weak, so
    a full-pad finger sweep moved the cursor about 11 px and read as "the
    multiplier does nothing".
- **New and reworked Math / Converter modules:**
  - **Min/Max** (`math.min_max`) — variadic node reporting the largest and
    smallest of its inputs on separate outlets. Only *wired* inputs count, so a
    spare pin doesn't peg the minimum at 0.
  - **Quantize** (`math.quantize`) — snaps to a grid of `factor` steps per unit
    (1 = integers, 2 = halves, 4 = quarters) with round / floor / ceil / trunc
    modes. An optional Factor pin overrides the body value while wired.
  - **Vec to Deflection** (`module.vec_to_deflection`, Converters) — splits a
    Vec2 into distance-from-centre and heading. Angle 0 is up and grows
    clockwise; the unit toggles between 0..1 and 0..360. A zero vector reads 0
    on both outputs rather than NaN.
  - All three are pinnable and gamepad-editable.
- **Mapping-output conflict warning** — when two mapping cards drive the same
  bus/sink pin the engine's merge keeps only one and the loser silently does
  nothing. Colliding cards now paint an amber outline and a ⚠ badge whose
  tooltip names the pin and the other module. Covers Remapper, Touch Zones,
  Virtual Menu and Lean; Macro ports and Virtual Menu targets are excluded
  because they merge by design.
- **Icon picker: "Gamepad inputs" category** — gamepad-control glyphs (faces,
  d-pad, bumpers/triggers, sticks and clicks, menu/system, touchpad click /
  touch / swipes / segments, paddles) that render in the *connected* pad's style
  and restyle live when you swap controllers. Available in every picker that
  already hosts the shared icon browser.
- **Window and canvas quality of life:**
  - Main window position, size and maximized state persist across launches (no
    more down-right cascade). A saved position on a monitor that is no longer
    present is dropped while keeping the size.
  - **Single interactive instance** per session: a second launch focuses the
    existing window and exits, so two copies can't fight over virtual devices
    and the elevated helper. GPU/monitor-loss recovery relaunches are exempt.
  - **Edge-scroll while dragging a wire** — the canvas pans when the cursor
    nears a viewport edge, so distant modules can be connected at a usable zoom.

### Changed

- **Negate is now "Inverse"** and gained a **unipolar** mode: instead of
  flipping the sign it mirrors inside `0..max`, so a 0→max ramp comes out
  max→0 and input past either end clips rather than going negative. The module
  id stays `math.negate`, so existing patches keep loading; a load migration
  retitles nodes still carrying the stock "Negate" name and leaves hand-renamed
  ones alone.
- **Touch Zones and Virtual Menu Ports mode now share one BSP zone tree.** Ports
  mode was the last hold-out computing zones from the raw grid, so dividing a
  Ports-mode zone made a full-width cut instead of a per-zone split and a
  Ports-mode radial menu edited incorrectly. An un-edited patch emits
  byte-identical port pin ids in the same order, and structural edits now
  preserve the downstream wiring of every surviving zone.
- **Touch Zones / Virtual Menu field navigation** was redesigned around a focus
  model (border / zone / seam) with a translucent highlight on the focused zone
  and a spatial, alternating zone↔border walk shared by the grid and radial
  renderers. The radial border editor (drag dividers, rotate the origin seam,
  double-click to recentre, +/− to add/remove) is now shared, so a pinned or
  overlaid radial field edits exactly like the node body.
- **Lean** is side tilt, not forward tilt, with the polarity corrected against
  real hardware, and it is now **gated on how the pad is actually being held**:
  each mode's gate reads the *smoothed* gravity estimate, so tilting far enough
  to rotate the pad out of the tested orientation can no longer collapse the
  gesture at its own extremes.
- The Guide-button summon for the config overlay was replaced by a
  user-assignable gamepad chord (the legacy settings fields are kept inert for
  back-compat).
- **Every pinnable value is now gamepad-editable**, wherever it is pinned: the
  Envelope's ADSR dots (with a sustain-line sub-mode) and all five of its
  setting rows, the Trigger Scope controls, the Virtual Menu "options" block and
  the Audio Stream Haptics EQ. Visual-only pins (scopes, vectorscope, 3D viewer,
  labels, SVG) stay pinnable for feedback but are no longer navigation targets,
  so a scope stacked over a real control can't intercept selection.
- Menu zone pickers exclude the menu's own pins (a zone could map to itself) and
  grey out analog outputs that make no sense for discrete zone selection —
  gamepad nav now honours the disable instead of mapping them anyway.

### Fixed

- **IMU frame, unified across every pad.** DualSense and Switch Pro delivered
  different accel frames, so the same physical tilt produced different values
  depending on the controller. The Sony parser had been swapping accel X/Y
  against its own gyro since April; the device layer now normalizes every pad to
  one canonical frame (x = forward, y = side, z = vertical).
  - The Gyro 3DOF module runs entirely in that frame, so Player/World modes no
    longer slant — a flat-on-table yaw stopped drifting the cursor up-and-over.
  - SDL sensor data is rotated into the canonical frame too (verified against the
    native parser rather than SDL's docs: accel and gyro need different sign
    permutations), and SDL touchpad Y is no longer flipped.
- **Switch Pro over Bluetooth.**
  - Gyro/accel no longer stream frozen values: the sensor-enable subcommand is
    re-asserted a few times over the first ~16 s after a wireless pad opens,
    giving the report-mode switch another chance once the link has settled.
  - The "frozen until reconnect" freeze is fixed: a raw-HID handle whose reads
    start returning 0 bytes after HidHide cloaks the device is now dropped and
    re-opened automatically once the stall passes 5 s (comfortably past the
    pad's transient ~3 s gaps), automating what a manual reconnect did.
- **HidHide cloaking for wireless pads.** The Bluetooth hardware-id needle used
  a 2-digit vendor source (`VID&02…`) while Windows reports a 4-digit one
  (`VID&0002…`) for paired controllers, so instance lookup returned nothing and
  wireless pads were never cloaked. Both forms match now.
- **Device enumeration.** A DInput pad surfaced by both SDL and gilrs is deduped
  at the merge (SDL wins, and a pad SDL can't open still comes through gilrs);
  SDL no longer opens FlexInput's own HIDMaestro XInput companion, which had
  been looping emulated output back in as a physical input.
- **HIDMaestro partial-install state** no longer strands the XUSB companion INF
  bound with its DLL gone (WUDFHost faulted on every load, and uninstall
  reported success while reinstall could never verify).
- **AutoMap bus reaches sink pins added after a node was saved** — a keymouse
  node saved before the `mouse_move` pins existed had them missing from its
  frozen pin list, so Touch Zones touchpad mouse silently did nothing. Current
  sink pins are now appended when building the target, with no patch migration.
- **3D controller viewer.**
  - Every viewer gets its own GPU state. Two visible viewers of the same model
    were sharing one slot, so with a sub-patch editor open beside an overlay pin
    the two cameras measured occlusion into the same query set and the overlay
    x-rayed everything.
  - X-ray line of sight is measured without occlusion queries (they return zero
    on some drivers), engages as fast as it clears, and no longer flickers when a
    part turns away from the camera.
  - Per-pin colour and model overrides live on the pin instead of a shared
    channel, so overlay swatch edits stick, alpha is preserved, and a pinned
    instance can't swallow a module-side `.fxcol` load.
  - A viewer inside a sub-patch now resolves its device instead of rendering an
    inert model with only gyro animating; button press travel scales by height
    rather than horizontal footprint.
- **Timer resolution and loop pacing.** `timeBeginPeriod(1)` raised the *global*
  system timer resolution, which Windows 11 honours only for the foreground
  process — backgrounded, the engine tick and device-I/O loop collapsed to
  ~64 Hz, so a gyro- or stick-driven mouse drew straight-line segments while
  another app was focused — and its system-wide 1 ms tick added DPC latency that
  stuttered other high-rate input such as an I2C-HID laptop trackpad. Both loops
  now wait on a per-thread high-resolution waitable timer (~0.5 ms precision, no
  global raise), with a process-level opt-out of timer throttling as backup.
- A swipe card's response-curve preview now traces the 1-D value along its own
  direction instead of the 2-D deflection magnitude, so the preview dot and the
  threshold line agree with what actually fires.
- Unwired input pins no longer glow with borrowed signals — the Gyro 3DOF module
  lit its Gyro and Accel pins in mismatched colours because two modules reuse the
  per-node signal slot for their own UI readouts.
- A pinned Remapper or Map Action in the config overlay no longer auto-captures
  input every frame; the mapping-card selection glow, curve dot highlight and
  bend handles now appear there (all of them were a per-viewport pass-counter
  mismatch, now handled once by a viewport-agnostic highlight subsystem).
- Rejecting a non-adjustable config pick no longer deadlocks and panics the app.
- In the overlay layout editors, clicking through a stack of overlapping items
  selects the one you cycled to — and dragging now moves *that* item instead of
  handing the drag to whatever sits on top.
- The overlay drops always-on-top around **every** blocking file dialog, not just
  one.

### Internal

- **Modular split.** `viewer.rs` went from 25,115 lines to a 1,255-line facade
  over 22 focused modules plus a crate-level `widgets` library; `app.rs` from
  14,981 to 5,866, with the I/O threads, graph building, window chrome, device
  pool, sub-patch editors, settings window and the whole gamepad-nav cluster
  moved out; `eval.rs` split into `eval/` with the module evaluators and tests
  lifted into their own files. Every move was verified verbatim, and all
  pre-split paths still resolve through glob re-exports.
- **Module registry seam** — engine eval dispatch, UI classification and the
  modules crate now meet through a registry, with Audio Stream Haptics gated
  behind a default-on `asth` cargo feature as the pilot for optional modules.
- **Documentation** — ten reference documents under `docs/` (architecture
  blueprint, engine internals, AutoMap system, UI architecture, devices, modules
  and network references, patch formats, development guidelines, and a docs
  README), followed by a full accuracy pass verifying every claim against source.

## [0.12.0-hotfix] - 2026-07-19

### Fixed

- **Virtual Menu driver suppression now happens at the source.** An open menu
  publishes a block request applied on the next tick, so its analog drivers
  reach only the menu's own navigation — not a mouse mapping, another module in
  the patch, or any sink — while the menu keeps steering off a pre-block
  snapshot. Four suppression modes: **Passthrough**, **Active** (block only
  drivers actually in use; gyro latches off its cursor leaving the deadzone,
  not raw rate), **Latch** (the first engaged driver owns the menu exclusively
  until it disengages), and **Full** (all enabled drivers while open).
- Selected zone cards fire a clean pulse and release — an off-bus output pin no
  longer latches pressed on the virtual pad.
- Press-mode Select works from a downstream Remapper (via a 1-tick macro
  carry-over, since a menu upstream of its own Select mapping is a feedback
  cycle).
- Editing a menu no longer resets its overlay size and placement: the rect
  write-back also lands in open sub-patch editors instead of being clobbered by
  their snapshot.
- Output AutoMap glow excludes suppressed driver pins.

## [0.12.0] - 2026-07-18

### Added

- **Virtual Menu module** — a pop-up grid/radial menu summoned by a mapped
  analog input (Macro-style named targeting), drawn on its own transparent,
  click-through overlay independent of the info overlay. Reuses the Touch Zones
  editor (BSP zones, partial dividers, per-zone mapping cards) plus a radial
  ring mode, per-zone name/icon, and hold/toggle/touch activation with optional
  input suppression while the menu is open.
- **Icon picker categories & search** — icons are embedded from
  `app/assets/general/` sub-folders at build time; the picker gains a category
  dropdown (default "All") and a name filter, shared by the Macro, Menu, and
  Touch Zones pickers. Ships a large [game-icons.net](https://game-icons.net/)
  set (CC BY 3.0, attributed in Settings, the README, and `ATTRIBUTION.md`).
- **Pinned Touch Zones / Menu style** — per-pin main/highlight colour overrides
  and a visibility mode (always show / show on touch / touched-zones-only, the
  last fading non-active zones to 20%) for pads pinned to a sub-patch layout or
  the screen overlay.
- **Info overlay** — a transparent, click-through, always-on-top layer over the
  whole screen (works over borderless/windowed games; exclusive fullscreen
  bypasses the compositor). Pin module UI elements onto it — from the tab
  canvas or from inside first-level sub-patches (Easy presets included) — and
  they render live with signal glow while every click passes through to the
  game underneath. Toggle it from the title bar (▣), a global keyboard
  shortcut (default `Ctrl+Shift+O`, re-bindable in Settings), or a learnable
  gamepad chord.
  - **Edit mode** (✏ button): drag, resize, recolor, and z-order pinned
    elements, and add the same Text/SVG/shape decorations as sub-patch
    layouts — the full layout toolbar, snap grid, and inspector are shared.
  - **Add element**: the overlay collapses to a glowing border while pinnable
    elements light up amber in the FlexInput window; click one and you're
    back on the overlay with the new pin selected, ready to place.
  - **Overlay frame rate** setting — the overlay paces its own repaint
    (default 60 FPS) independent of the background repaint rate, so pinned
    readouts stay smooth on top of a game while the main window idles.
  - Overlay layouts persist per patch tab (workspace, save files, recovery).

### Fixed

- Colour picker no longer darkens toward black or clamps RGB to the alpha value
  at reduced opacity — colour params are read as straight (un-premultiplied)
  bytes end to end, so menus and materials render the colour you picked.
- Double-clicking a zone divider recentres it between its immediate neighbours
  instead of overshooting and squashing the next zone (radial and grid editors).
- 3D viewer: each stick's dome / cap / rim are treated as one object for x-ray
  occlusion, so a cap covering its own dome no longer strobes the whole stick
  transparent.
- Switch Pro gyro now uses ±2000 dps like the other controllers, so a physical
  rotation reads the same normalized value on every pad.
- Transparent child windows no longer composite as an opaque white sheet on
  Win11 + AMD (missing `WS_EX_NOREDIRECTIONBITMAP` at window creation), and
  window resizes no longer churn the swapchain through stale buffered sizes.

## [0.11.7] - 2026-07-12

### Added

- **Touch Zones module** — divide a touchpad into a BSP tree of zones (including
  partial / in-zone dividers) and map each to buttons, chords, mouse, sticks, or
  scroll. Per-trigger activation glow, drag-reorder, combo capture, hold-zones,
  a per-zone adaptive relative/absolute centre, and full gamepad navigation.
- **Macro Output module** — user-created named, typed, iconed output ports
  (Bool / Float / Vec2 / Any) addressable BY NAME from Remapper, Touch Zones, and
  Lean pickers with no wires; custom SVG icons can be embedded into the patch.
- **Per-card response curves + activation thresholds** — every analog mapping
  card (Remapper, Lean, Touch Zones) gets its own response curve editor and an
  optional manual activation threshold (a horizontal line on the curve's output:
  the binding holds while the shaped value sits on/above it, releasing when it
  dips below). Shared Copy/Paste/Save/Load with the Response Curve module, and
  full gamepad navigation into the graph + threshold. Analog triggers are now
  captured as analog inputs during Learn so they can carry a curve.
- Horizontal + analog scroll for the virtual mouse.
- **Network Send / Network Receive modules** (Network category). Carry the
  AutoMap gamepad bus between two FlexInput instances over the network: wire a
  physical pad into **Network Send** on one PC and a **Network Receive** into a
  virtual pad on another. Three transport tiers, chosen per node:
  - **LAN (UDP)** — plaintext, IP + port only (also works over WAN with a static
    IP or port forward).
  - **Secure (PSK)** — the same UDP path with ChaCha20-Poly1305 authenticated
    encryption keyed by a shared passphrase (HKDF-SHA256), replay-protected.
  - **P2P (code)** — dial-by-code over [iroh](https://www.iroh.computer): the
    Receive node shows a short pairing **code** (its cryptographic identity); the
    Send node pastes it. No IP, no port, no port-forward — iroh hole-punches a
    direct connection and falls back to a relay when it can't, so it works
    through NAT, CGNAT, and VPNs. Encryption and authentication come from the
    keypair (the code can't be impersonated), so no passphrase is needed.
- **Keep-saved toggle** on the P2P tier: the pairing code / node key are NOT
  written to patches or workspace backups by default (so a shared patch never
  leaks them and each restart starts fresh); tick **Keep saved** to persist a
  stable code that travels with the patch.
- **Bidirectional haptics**: rumble, light bar, and adaptive-trigger feedback the
  game requests on the receiving PC's virtual pad travels back over the same link
  to the physical pad, riding the existing AutoMap feedback path.
- **Fail-safe**: if no valid packet arrives within a configurable staleness
  window (default 200 ms), the receive node publishes a neutral frame (sticks
  centered, buttons released) so a dropped link can never leave inputs stuck; and
  a physical pad's haptics are actively zeroed when their producer disappears.

## [0.10.7] - 2026-07-03

A new Vec Reshaper module for fighting analog-stick "diagonal stickiness" —
directional reshaping of a Vec2 with a visual editor.

### Added

- **Vec Reshaper module** (Processing category, Vec2 → Vec2). Reshapes a stick
  vector as a function of DIRECTION, which the radially-symmetric Vec Response
  Curve cannot do. Two orthogonal controls: a per-direction **Boundary** that
  sets the reachable output envelope (1.0 = circle, √2 = the square's corner, so
  a round stick can be expanded to fill a square for games that expect square
  response), and a per-direction **Gain** that accelerates/decelerates within
  that envelope (push diagonals faster to kill diagonal stickiness). One quadrant
  is edited; the rest mirror it (4-way, or X-mirror for asymmetric up/down).
- **Visual editor** on the node body: a direction→value curve (grid + snap on
  both axes) with a Gain/Boundary toggle, plus a live 2D pad showing the unit
  circle, the reshaped envelope, and a smooth **stretch-field gradient** (blue =
  accelerated, red = decelerated, transparent at neutral) so the internal shaping
  is visible without moving the stick. Live input→output dots trace the current
  deflection. Presets: Circle, Square, Diag+. Every element is individually
  pinnable in Easy mode and gamepad-navigable.

Gamepad navigation now reaches every Audio Stream Haptics control in Easy mode.

### Fixed

- **Audio Stream Haptics pinned elements are now editable via gamepad
  navigation.** The module was missing from the Easy-mode nav dispatch, so its
  pinned rows were selectable but not editable. All calibration rows (Volume,
  Release, Crossover, Amplitude floor/ceiling/curve, Balance, Swap, Rumble mix)
  and the capture-mode block (App/Focused/System + include-children) now route
  through the unified multi-field editor. The scope's EQ points are dot-editable
  through the same curve-dot path as Response Curve widgets (South enters,
  LS/dpad highlights a dot, RT/LT add/remove at the cursor, South edits a dot).

## [0.10.5] - 2026-07-01

SDL3 gamepad support for controllers FlexInput doesn't handle natively, and the
extra rear-paddle / misc buttons those pads expose, mappable through the AutoMap
system.

### Added

- **SDL3 gamepad backend** for controllers FlexInput doesn't parse natively
  (Steam Controller, 8BitDo, arcade sticks, third-party pads). gilrs and the
  raw-HID path keep the pads they handle well (Xbox/XInput, DualShock 4,
  DualSense, Switch Pro) with their tuned gyro/touchpad/HD-haptic overrides; SDL
  is enumerated only for pads that classify as generic, filtered by VID/PID so no
  controller is surfaced twice. For those pads it relays sticks, buttons, analog
  triggers, gyro/accel, touchpad, and the extra paddle/misc buttons. SDL is built
  from source and linked statically — no extra DLL to ship.
- **Extra buttons in the AutoMap system.** Rear paddles (`btn_paddle_l1/r1/l2/r2`)
  and misc buttons (`btn_misc1..6`) are now part of the canonical AutoMap pin set,
  so they can be mapped to anything via Remapper and other AutoMap modules. Rear
  paddles render a generic labeled icon (PL1/PR1/PL2/PR2); labels are
  device-agnostic for now.

## [0.10.4] - 2026-07-01

HidHide masking of remapped physical controllers, exact XInput player-slot
control, same-family physical/virtual pad fixes, Audio Stream Haptics raw
analysis outputs, and mixed-output smoothing.

### Added

- **HidHide masking** of remapped physical controllers via the elevated
  HIDMaestro helper, so a game sees only the virtual pad and not the physical
  device behind it. Masking is reconciled on device/patch changes and toggleable
  from Settings.
- **Exact XInput player-slot control:** a slot-reorder engine plus on-canvas and
  Easy-mode slot indicators, with safe virtual re-arrival so a re-created pad
  reclaims its slot. Resolves physical pads reading from the wrong slot after
  focus loss.
- **Audio Stream Haptics — raw analysis output pins.** Six new Float outputs
  after the AutoMap passthrough expose the raw two-band decomposition *before*
  the carrier/modulator (AM/RM) blend: per-band/per-side envelope followers
  (`LF/HF EF L/R`) and each band's carrier frequency in Hz (`LF/HF Hz`). Wire
  them to scopes/readouts or drive other modules from the audio analysis.
- **Audio Stream Haptics — pinnable capture-mode block.** The App/Focused/System
  selector (with its process picker and status line) can now be pinned to a
  sub-patch body like the calibration rows.
- **Braid mixed output (experimental):** optional Settings toggle that makes the
  virtual-gamepad and keyboard/mouse outputs **submit in strict alternation** (a
  shared turn token) so a gamepad HID report and a mouse `SendInput` never land
  in the same instant. Neither stream is muted or zeroed — the mouse accumulates
  between its turns (no motion lost) and an idle mouse just passes its turn, so it
  never chops the pad. Pacing is a per-lane rate: **Real-time** (fastest, lowest
  latency — limited only by the polling/mouse rate) or 500 / 250 / 125 Hz. For
  empirically probing games whose input arbiter behaves differently under
  simultaneous mixed output (confirmed to recover a game that lost mouse input
  intermittently under FlexInput). Off by default; effect is game-specific.

### Changed

- **Smoother virtual mouse with mixed output:** the Virtual Keyboard & Mouse
  emission loop now scales motion by the *real* elapsed time each tick instead of
  assuming a perfect interval, so cursor speed no longer lurches under scheduler
  jitter when a virtual gamepad is flushing concurrently. The loop also runs at
  1 kHz (was 500 Hz), halving the integer-pixel stair-step so slow stick-aim
  reads smoother.
- **Physical-mouse suppression is now configurable and game-aware.** It is
  automatically forced OFF in "mixed mode" (a virtual gamepad active alongside
  the keyboard/mouse), since games that warp/recenter the cursor each frame would
  otherwise make virtual mouse aim stutter. New Settings: a master on/off toggle
  and an adjustable release window (50–2000 ms, default 500).
- The virtual-mouse emission thread now runs at `TIME_CRITICAL`, and its per-tick
  motion is clamped to ≤4 ms of travel, so an occasional scheduler gap no longer
  discharges as a single cursor jump under heavy game load.

### Fixed

- **Physical/virtual same-family pad crossing.** A physical controller no longer
  freezes or reads from the wrong device when a virtual pad of the same family is
  present (DualSense gilrs-walk vs hidapi index crossing; XInput slot/Steam
  consolidation). Physical XInput is now read directly via `XInputGetState` so it
  survives focus loss, and the physical pad is correlated to its real slot.

## [0.10.2] - 2026-06-27

Touchpad output bindings for Remapper/Lean, a combiner mapping fix, and a
HIDMaestro driver-uninstall path with on-demand install from Easy mode.

### Added

- **Touchpad / swipe / mic output bindings** in the Remapper and Lean (3DOF→2D)
  "Special" picker. The picker is now a button (mouse-clickable cells + gamepad
  nav, same popup for both) offering the three DualSense touch zones, touchpad
  click, horizontal/vertical analog swipe (gated to analog inputs), and the
  DualSense mic button. The engine synthesizes real touch points from these
  bindings, stacking up to the two the hardware supports.
- **Uninstall HIDMaestro driver** path: tears down all live virtual device nodes,
  then removes every installed driver package via the elevated helper (new
  `UninstallDriver` IPC request + `deploy::uninstall_driver`, with an
  `Uninstall`/`Uninstalling` device-op and progress state).
- Easy mode gamepad output card stays **enabled when the driver is absent** —
  selecting a model installs HIDMaestro on demand (one admin prompt) via the
  normal create path, with a hint shown.

### Fixed

- **Combiner SORT** now picks the first *asserted* port (with fallback to the
  first port), so a Remapper's mapped output is no longer clobbered by a raw
  pass-through bus port — fixes broken gamepad button→button remapping inside a
  sub-patch (you'd get neither button, or both lighting up).
- **Touchpad combo logic:** buttons in a touch combo only *gate* the finger
  (activate it), while analog inputs drive the swipe axes — no longer "stuck at
  full value." Opposite cardinals of one axis cover both halves; a combo can map
  e.g. button + left-stick (all directions) to both touchpad-point axes.
- **Gate-button suppression for multi-axis touch combos:** a combo mixing
  opposite cardinals of one axis (which can never be simultaneously held) now
  correctly consumes its gate button from pass-through while active, instead of
  leaking it through.

## [0.10.0] - 2026-06-26

This release replaces the ViGEm backend with a pure-Rust HIDMaestro virtual-device
stack (Xbox 360 / XInput, DualShock 4, DualSense), adds a driver-free Audio Stream
Haptics module, and ships a large batch of rumble, device-fidelity, and UI fixes.

### Added

#### HIDMaestro — pure-Rust virtual devices (ViGEm removal)
- Pure-Rust HIDMaestro shared-memory client and HID descriptor parser + report
  encoder (DS4 path), with plain-HID device create/teardown entirely in Rust.
- `VirtualDevice` adapter wiring HIDMaestro into the existing virtual-device API.
- Driver availability probe, installed-INF discovery, and an elevated helper that
  deploys the driver (certificate + `pnputil`), bundled into the app via self
  re-exec rather than a separate binary.
- App integration: HIDMaestro outputs in Advanced mode, device persistence
  setting, and a per-instance driver config so devices report their real VID/PID.
- Working virtual **Xbox 360 / XInput** pad, including rumble-in across all rumble
  APIs, with customizable poll rate, multi-pad support, and a forked driver that
  returns real DualSense feature reports.
- Virtual **DualSense** touchpad emit and virtual→physical forwarding of DualSense
  LEDs and adaptive triggers.
- Gyro/accel encoding, touchpad-neutral handling, profile-driven rumble, and
  friendly device names.

#### Audio Stream Haptics
- Driver-free Audio Stream Haptics module (WASAPI loopback → rumble routing).

#### Devices & rumble
- Physical DualShock 4 touchpad decoding.
- Per-device rumble shaping UI; forwarding of game rumble from HIDMaestro virtual
  pads to physical controllers.
- Single gamepad output card with model selector + rumble range (Easy mode).

### Changed
- `cargo run` / `cargo build` at the workspace root now resolve to the GUI app.
- Async virtual-device lifecycle with a progress overlay and driver reinstall flow.
- Combine feedback from multiple virtual sinks onto a single physical pad.
- Persist setting clarified as HIDMaestro-only (not ViGEm).
- Foreground-gated GPU-loss stall handling.

### Fixed
- **Rumble:** Switch Pro HD-rumble write path, legacy-rumble pins routed to the HD
  voice coil, peak-hold so a same-tick on→off pulse survives, default HD-rumble
  frequency, and physical feedback delivered even under bypass.
- **Device fidelity:** DS4/DualSense digital L2/R2 triggers, DS4 read-back falling
  through to a gilrs WGI axis scramble, DS4 IMU/touchpad byte offsets (+2/+3 too
  high), and virtual pads no longer reporting a false 100% / physical battery.
- **Own-virtual detection:** distinguish own emulated pads from real same-VID/PID
  controllers by HID instance path / USB product string; restore tagging for both
  ViGEm (Xbox/DS4) and HIDMaestro pads.
- **Teardown reliability:** remove HID children and sweep orphaned ghost children
  on teardown, clean up orphans only on first hello, survive abrupt exit without
  orphaning nodes, guarantee a single helper across close→reopen and overlap, and
  collapse teardown to one device enumeration with parallel `pnputil`.
- **Permissions:** grant the unelevated app pipe and Global SHM write access
  (fixes OS error 5).
- **Persistence:** stop destroying virtual nodes on clean exit when persist is on,
  and restore helper persist after GPU recovery even when stalled.
- **UI:** restore node-drag and param edits inside the sub-patch editor, keep live
  visuals animating in the sub-patch editor, restore last-active tab on launch with
  per-canvas pan/zoom, manual MIDI refresh to stop periodic audio disruption,
  exclude battery from AutoMap port/wire glow, and kill the startup low-battery
  warning (show physical pad battery instead).
- **Devices:** stop ~2s input gaps caused by hidapi refresh on the I/O thread.

[0.10.0]: https://github.com/x-iso/FlexInput/compare/v0.9.7...v0.10.0
