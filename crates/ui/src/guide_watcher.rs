//! Background gamepad-shortcut chord watcher, driven by the shared
//! `proc_device_signals` map.
//!
//! This thread is the single engine for gamepad shortcuts, so they fire even
//! while a *game* holds focus. It runs on its own thread and reads the same
//! signal map the I/O thread publishes, detecting the user's assigned chords
//! regardless of which window is foreground.
//!
//! The "only in gamepad navigation" setting scopes WHICH pad may fire the four
//! window shortcuts (see-through / panic / info-overlay / pin), via
//! [`ChordWatchConfig::nav_only`] + the nav-device set the UI publishes:
//!  * OFF — they fire from ANY connected pad, unconditionally.
//!  * ON  — they fire only from a pad currently selected for UI navigation; if
//!    none is selected, they don't fire.
//! The **config-overlay** chord ignores the setting and always fires from any
//! pad (its whole purpose is to be summonable mid-game).
//!
//! Why the shared map and not a private `Gilrs` instance: DualSense's PS button
//! and Switch's Home aren't exposed through gilrs's standard XInput/HID mapping
//! on Windows — only through the raw HID parsing the I/O thread does in
//! `flexinput-devices::gilrs_backend`, which publishes to `proc_device_signals`.
//! Reading the same map gets correct detection for every surfaced controller.
//!
//! Detection: a chord is "held" when every button in its combo is pressed on
//! ONE non-virtual device (FlexInput's own virtual pads `gilrs:<kind>:v<N>` are
//! excluded — a mapped press loops back through them and would double-fire).
//! Firing follows the configured press mode via the shared
//! [`crate::gamepad_nav::chord_fire`] helper, so it matches the in-app shortcut
//! semantics exactly (`down` / `long` / `double` + `gap_ms`). A startup grace
//! window and a per-target post-fire refractory absorb BT-handshake noise and
//! duplicate-device echoes.
//!
//! Shortcuts are EXCLUSIVE, in two senses:
//!  * Against each other: when one assigned combo is a strict subset of
//!    another (Home vs Home+D-pad), holding the larger one cancels the smaller
//!    for the rest of that hold, and an `On press` subset fires on RELEASE
//!    instead (it can't know at the press edge whether a larger chord follows).
//!  * Against the game and FlexInput's own nav: the buttons a shortcut is using
//!    are published as an owned `(device, pin)` set ([`owned_pins`]). The engine
//!    zeroes them before every tick and gamepad nav masks them out, each until
//!    that button is released.
//!
//! The widget being worked in comes first, though: the buttons it acts on, on the pads
//! driving FlexInput's nav ([`NavClaims`], published by the UI), are left to it - a shortcut
//! with one of them in it doesn't see it pressed, and doesn't take it.
//!
//! Leaders ([`LEADER_PINS`]: Home, Capture) are HELD BACK rather than simply
//! withheld: a leader press no shortcut ended up using is replayed to the game
//! as a short tap on release ([`Leaders`]), unless the user gave Home to
//! FlexInput outright ([`ChordWatchConfig::home_exclusive`]).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use flexinput_core::Signal;

use crate::gamepad_nav::{chord_fire, ChordFireState};

/// System buttons allowed to bind a shortcut ON THEIR OWN (no combo): the
/// Guide/PS/Home button and the Capture / Mic-mute button.
pub const STANDALONE_CHORD_PINS: &[&str] = &["btn_guide", "btn_mute", "btn_capture"];

/// Buttons a shortcut LEADS with. One that belongs to an assigned shortcut is
/// held back from the game whenever it's pressed, and while it's held the rest
/// of its combos' buttons are too — so Home+D-pad never leaks the D-pad press.
/// A press no shortcut used is replayed on release (see [`Leaders`]).
///
/// ❗ Not Mic-mute, though it may bind alone: games bind it natively, so it is
/// an ordinary chord button — withheld only once its whole chord is held.
const LEADER_PINS: &[&str] = &["btn_guide", "btn_capture"];

/// How long a replayed leader tap is held on the game's side. Several frames at
/// any game's rate; the watcher's poll stretches it by up to one interval.
const REPLAY_PULSE: Duration = Duration::from_millis(100);

/// One assigned shortcut chord: the buttons plus its press mode / time gap.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShortcutSpec {
    /// The chord buttons (canonical pin ids, e.g. `["btn_lb", "btn_rb"]`), or a
    /// single allowed button (`btn_guide` / `btn_capture`).
    pub combo: Vec<String>,
    /// Press mode: `"down"` | `"long"` | `"double"` (see `chord_fire`).
    pub mode: String,
    /// Time gap (ms) the mode reads (hold time / inter-tap gap).
    pub gap_ms: f32,
}

/// Live config for the watcher, shared with the UI thread (which republishes it
/// whenever a binding changes). A `None` target is unassigned.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChordWatchConfig {
    /// When true, the four window shortcuts (see-through, panic, overlay, pin) fire
    /// only from a gamepad currently selected for UI navigation — restricted to the
    /// device set the UI publishes. When no nav device is selected they don't
    /// fire at all. The three chords that summon something OVER the game (config
    /// overlay, phase tuner, mappings preview) ignore this and fire from any pad:
    /// needing the pad to already be driving the UI would defeat the point.
    pub nav_only: bool,
    /// When true, a Home press no shortcut used is swallowed instead of
    /// replayed to the game. Home only — Capture is always replayed.
    pub home_exclusive: bool,
    pub seethrough: Option<ShortcutSpec>,
    pub panic: Option<ShortcutSpec>,
    pub overlay: Option<ShortcutSpec>,
    pub pin: Option<ShortcutSpec>,
    pub config: Option<ShortcutSpec>,
    /// The phase tuner over the game: from any pad, like the config overlay's.
    pub phase: Option<ShortcutSpec>,
    /// The mappings preview over the pad: from any pad, like the config overlay's.
    pub mappings: Option<ShortcutSpec>,
    /// The previous / next patch tab: from the nav pads, like the window shortcuts.
    pub tab_prev: Option<ShortcutSpec>,
    pub tab_next: Option<ShortcutSpec>,
    /// The active patch's own chords with a leader in them: a mapping card on
    /// Home + B (turning a layer on, say). See [`patch_chords_held`].
    pub patch_chords: Vec<Vec<String>>,
}

/// The buttons FlexInput's gamepad nav is using right now - the widget being worked in, or a
/// list open over it - on the pads driving it. The UI republishes it every frame, empty while
/// nav isn't driving (FlexInput unfocused, say). Contextual buttons win: on those pads the
/// watcher sees them unpressed, so a shortcut assigned to a chord with one of them in it
/// neither fires nor takes the button away from the widget.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NavClaims {
    pub devices: HashSet<String>,
    pub pins: HashSet<String>,
}

impl NavClaims {
    fn claims(&self, dev: &str, pin: &str) -> bool {
        self.pins.contains(pin) && self.devices.contains(dev)
    }
}

/// `snap` with the buttons `claims` leaves to FlexInput's nav unpressed.
fn unclaimed(snap: &SignalMap, claims: &NavClaims) -> SignalMap {
    let mut out = snap.clone();
    for ((dev, pin), val) in out.iter_mut() {
        if claims.claims(dev, pin) {
            *val = Signal::Bool(false);
        }
    }
    out
}

/// The six toggle flags the watcher raises; the UI loop consumes each once per
/// frame and applies the corresponding action. Shared (each is its own `Arc`)
/// with the keyboard-hotkey listeners, which raise the same flags.
#[derive(Clone)]
pub struct ShortcutToggles {
    pub seethrough: Arc<AtomicBool>,
    pub panic: Arc<AtomicBool>,
    pub overlay: Arc<AtomicBool>,
    pub pin: Arc<AtomicBool>,
    pub config: Arc<AtomicBool>,
    pub phase: Arc<AtomicBool>,
    pub mappings: Arc<AtomicBool>,
    pub tab_prev: Arc<AtomicBool>,
    pub tab_next: Arc<AtomicBool>,
}

const POLL_INTERVAL: Duration = Duration::from_millis(33); // ~30 Hz
/// Post-fire refractory. A physical press mapped through to a virtual pad can
/// come back as a second edge on another device a poll or two later (and this
/// machine has been seen surfacing outright duplicate pads); the window absorbs
/// that echo. Longer than any loopback latency, shorter than a human re-toggle.
const TOGGLE_REFRACTORY_MS: u64 = 400;
/// The refractory of the tab shortcuts: short enough to step along several tabs in a row
/// with Home held, still past a loopback echo of the press.
const TAB_REFRACTORY_MS: u64 = 150;
/// Grace window after the thread starts before any fire is honored. Covers a
/// controller present at launch whose BT handshake / first raw-HID reports can
/// momentarily latch buttons true.
const STARTUP_GRACE_MS: u64 = 750;

/// Per-target edge/timing state kept across poll iterations.
#[derive(Default)]
struct TargetWatch {
    fire_state: ChordFireState,
    last_toggle: Option<Instant>,
    /// A larger shortcut containing this combo was held during the current
    /// hold, so the press is its, not ours. Cleared on release.
    cancelled: bool,
}

type SignalMap = HashMap<(String, String), Signal>;

/// Which physical controller a device id belongs to, for chord purposes.
///
/// ⭐ **A split controller is two devices and one pad.** Joy-Con 2 halves
/// enumerate separately — they connect separately, and either can be used
/// alone — so the left half publishes Minus, L and the D-pad while the right
/// publishes Home, Plus and the face buttons. Nothing links them.
///
/// ❗ That made every cross-half chord impossible. `combo_held` requires ONE
/// device to hold the whole combo, which is right for keeping two PLAYERS' pads
/// from jointly firing a shortcut — but a grip is one player, and Home lives on
/// the right half while most of what anyone would pair it with lives on the
/// left. The shortcut simply never fired, with nothing to see anywhere.
///
/// Grouping the halves restores the intent: one player, one pad. Two grips in
/// the room would share a group, since the halves carry no pairing information
/// to tell one grip from another — worth knowing, and still strictly better
/// than a chord that cannot fire at all.
fn chord_group(dev: &str) -> &str {
    // Only SPLIT controllers group. A classic pad is one device and one
    // controller, so it must not share a group with anything.
    if dev.starts_with("jc2:") {
        return "jc2";
    }
    // The original Joy-Con's halves too (`sdl:joycon_l:…`), apart from any
    // Joy-Con 2: those are someone else's grip.
    if matches!(crate::canvas::remapper_icons::phys_pad_slug(dev), Some("joycon_l" | "joycon_r")) {
        return "joycon";
    }
    dev
}

/// Each trigger's analog pin, and the button a shortcut names it by.
const TRIGGER_BUTTONS: [(&str, &str); 2] = [("left_trigger", "btn_lt_dig"), ("right_trigger", "btn_rt_dig")];

/// `snap` with each pad's trigger buttons pressed where its calibration presses them - its
/// point on the travel within its range, with its band and its debounce - rather than where
/// the pad's own flag does, which can be early. `crossings` carries each pad's triggers from
/// poll to poll, `dt` seconds apart; a pad with no calibration has the stock one.
fn calibrated_triggers(
    snap: &SignalMap,
    cals: &HashMap<String, flexinput_engine::eval::PadCalibration>,
    crossings: &mut HashMap<String, [flexinput_core::automap::TriggerCrossing; 2]>,
    dt: f32,
) -> SignalMap {
    let mut out = snap.clone();
    let stock = flexinput_engine::eval::PadCalibration::default();
    let pads: HashSet<&String> = snap.keys()
        .filter(|(_, pin)| TRIGGER_BUTTONS.iter().any(|(analog, _)| pin == analog))
        .map(|(dev, _)| dev)
        .collect();
    crossings.retain(|dev, _| pads.contains(dev));
    for dev in pads {
        let cal = cals.get(dev).unwrap_or(&stock);
        let cross = crossings.entry(dev.clone()).or_default();
        for (side, (analog, button)) in TRIGGER_BUTTONS.into_iter().enumerate() {
            let Some(raw) = snap.get(&(dev.clone(), analog.to_string())) else { continue };
            let right = side == 1;
            let (edges, hold) = cal.trigger_edges(right, crate::gamepad_nav::NAV_TRIGGER_LEAST);
            cross[side].step(&edges, cal.trigger(right, raw.as_float()), dt, hold);
            // An analog trigger that stays at zero while its button presses is a digital one.
            let button_down = snap.get(&(dev.clone(), button.to_string())).is_some_and(|b| b.as_bool());
            let down = cross[side].down() || (raw.as_float() <= 0.0 && button_down);
            out.insert((dev.clone(), button.to_string()), Signal::Bool(down));
        }
    }
    out
}

/// True when one physical controller holds every button in `combo`.
/// When `device_filter` is `Some`, only devices in that set are considered (used
/// to restrict the four window shortcuts to the nav-selected pads).
fn combo_held(snap: &SignalMap, combo: &[String], device_filter: Option<&HashSet<String>>) -> bool {
    if combo.is_empty() { return false; }
    held_by_group(snap, combo, device_filter)
        .values()
        .any(|held| held.len() >= combo.len())
}

/// Per controller group, which of `combo`'s buttons are currently held.
/// ❗ The set of BUTTON IDS, not a count: the two halves of a grip both publish
/// `btn_sl`, so counting hits would let one button pressed on both halves
/// satisfy a two-button chord.
fn held_by_group<'a>(
    snap: &'a SignalMap,
    combo: &[String],
    device_filter: Option<&HashSet<String>>,
) -> HashMap<&'a str, HashSet<&'a str>> {
    let mut per_group: HashMap<&str, HashSet<&str>> = HashMap::new();
    for ((dev, sig), val) in snap.iter() {
        if !device_eligible(dev, device_filter) { continue; }
        if !matches!(val, Signal::Bool(true)) { continue; }
        if combo.iter().any(|p| p == sig) {
            per_group.entry(chord_group(dev)).or_default().insert(sig.as_str());
        }
    }
    per_group
}

/// A physical pad that may drive shortcuts: never FlexInput's own virtual pads,
/// and only the nav-selected ones when `device_filter` is set.
fn device_eligible(dev: &str, device_filter: Option<&HashSet<String>>) -> bool {
    if crate::app::is_own_virtual_gilrs_id(dev) { return false; }
    device_filter.map_or(true, |f| f.contains(dev))
}

/// True when `big` holds every button of `small` plus at least one more.
fn strict_superset(big: &[String], small: &[String]) -> bool {
    big.len() > small.len() && small.iter().all(|p| big.contains(p))
}

/// Evaluate one target: if its chord fires (past grace + refractory), raise the
/// toggle flag. Resets edge state when the target is unassigned.
///
/// `superset_assigned` = some other assigned shortcut strictly contains this
/// combo; `superset_held` = one of those is fully held right now. The first
/// moves an `On press` shortcut to fire on release; the second cancels this
/// shortcut for the rest of the hold.
///
/// Returns true when the chord fired this poll — even inside the startup grace
/// or the refractory, where the flag isn't raised: the press was still meant
/// for a shortcut, so a leader in it must not be replayed to the game.
fn service_target(
    tw: &mut TargetWatch,
    spec: &Option<ShortcutSpec>,
    toggle: &AtomicBool,
    held: bool,
    superset_assigned: bool,
    superset_held: bool,
    started_at: Instant,
    refractory_ms: u64,
) -> bool {
    let Some(spec) = spec else {
        // Unassigned (or handled elsewhere): clear state so a later re-assign
        // starts from a clean edge instead of swallowing the first press.
        *tw = TargetWatch::default();
        return false;
    };
    if spec.combo.is_empty() { return false; }
    let now = Instant::now();
    // Home long-press must not fire because Home was the first half of
    // Home+D-pad: the larger chord owns the whole hold.
    if held && superset_held { tw.cancelled = true; }
    // ❗ An `On press` subset can't fire at the press edge — the larger chord
    // may still be on its way — so it waits for the release and fires only if
    // nothing larger was held in between.
    let defer_to_release = superset_assigned
        && !matches!(spec.mode.as_str(), "long" | "double");
    let was_down = tw.fire_state.down;
    let fired = chord_fire(&mut tw.fire_state, held, &spec.mode, spec.gap_ms, now);
    let cancelled = tw.cancelled;
    if cancelled { tw.fire_state.cancel_hold(); }
    if !held { tw.cancelled = false; }
    let fire = if defer_to_release { was_down && !held } else { fired };
    if fire && !cancelled {
        let in_grace = now.duration_since(started_at)
            < Duration::from_millis(STARTUP_GRACE_MS);
        let in_refractory = tw.last_toggle
            .map(|t| now.duration_since(t) < Duration::from_millis(refractory_ms))
            .unwrap_or(false);
        if !in_grace && !in_refractory {
            toggle.store(true, Ordering::Relaxed);
            tw.last_toggle = Some(now);
        }
    }
    fire && !cancelled
}

/// One assigned shortcut with the pads allowed to drive it (`None` = any pad).
type Target<'a> = (&'a Option<ShortcutSpec>, Option<&'a HashSet<String>>);

/// The `(device, pin)` pairs the shortcuts own this poll — withheld from the
/// game (engine source-block) and from FlexInput's gamepad nav.
///
/// Per shortcut, per controller group:
///  * a leader ([`LEADER_PINS`]) in its combo is owned always — held back;
///    [`Leaders`] decides whether the game gets it replayed;
///  * while a leader is held, or the whole combo is, every button of the combo
///    is owned — the leader rule is what catches the D-pad of Home+D-pad before
///    it lands, since the watcher polls slower than the engine ticks.
/// Plus anything owned last poll that is still pressed: ownership ends at the
/// button's own release, not the chord's, or letting go of Home first would
/// hand a still-held D-pad to the game mid-press.
///
/// Only keys the snapshot actually has are owned (blocking a key inserts it
/// into the engine's view). Owning a digital D-pad direction also owns the
/// pad's hat pins, which carry the same press on Switch / PlayStation pads.
fn owned_pins(
    snap: &SignalMap,
    targets: &[Target],
    prev: &HashSet<(String, String)>,
    claims: &NavClaims,
) -> HashSet<(String, String)> {
    let mut out: HashSet<(String, String)> = HashSet::new();
    // Never a button the widget being worked in uses: Home held round a D-pad the widget is
    // stepping with left the widget without its D-pad.
    let mut own = |dev: &str, pin: &str| {
        let key = (dev.to_string(), pin.to_string());
        if snap.contains_key(&key) && !claims.claims(dev, pin) { out.insert(key); }
    };
    for &(spec, filter) in targets {
        let Some(spec) = spec else { continue };
        if spec.combo.is_empty() { continue; }
        let held = held_by_group(snap, &spec.combo, filter);
        let devs: HashSet<&str> = snap.keys()
            .map(|(d, _)| d.as_str())
            .filter(|d| device_eligible(d, filter))
            .collect();
        for dev in devs {
            let group_held = held.get(chord_group(dev));
            let leader_held = group_held.map_or(false, |h|
                h.iter().any(|p| LEADER_PINS.contains(p)));
            let whole_held = group_held.map_or(false, |h| h.len() >= spec.combo.len());
            for pin in &spec.combo {
                if leader_held || whole_held || LEADER_PINS.contains(&pin.as_str()) {
                    own(dev, pin);
                }
            }
        }
    }
    for (dev, pin) in prev {
        if matches!(snap.get(&(dev.clone(), pin.clone())), Some(Signal::Bool(true))) {
            own(dev, pin);
        }
    }
    let dpads: Vec<String> = out.iter()
        .filter(|(_, p)| p.starts_with("dpad_") && p != "dpad_x" && p != "dpad_y")
        .map(|(d, _)| d.clone())
        .collect();
    for dev in dpads {
        for hat in ["dpad", "dpad_x", "dpad_y"] {
            let key = (dev.clone(), hat.to_string());
            if snap.contains_key(&key) { out.insert(key); }
        }
    }
    out
}

type Keys = HashSet<(String, String)>;

/// A D-pad direction's hat keys go with it.
fn with_hat(snap: &SignalMap, dev: &str, pin: &str, out: &mut Keys) {
    out.insert((dev.to_string(), pin.to_string()));
    if pin.starts_with("dpad_") && pin != "dpad_x" && pin != "dpad_y" {
        for hat in ["dpad", "dpad_x", "dpad_y"] {
            let key = (dev.to_string(), hat.to_string());
            if snap.contains_key(&key) { out.insert(key); }
        }
    }
}

/// The patch's own leader chords ([`ChordWatchConfig::patch_chords`]) held whole on a
/// controller right now: their buttons, which go to the patch rather than being withheld
/// for a shortcut. A leader is withheld while it's held, so a card on Home + B never saw
/// Home: it never fired, and B went to the game. A shortcut over one of the chord's
/// buttons held whole as well wins: then the chord isn't let through.
fn patch_chords_held(snap: &SignalMap, chords: &[Vec<String>], targets: &[Target]) -> Keys {
    let mut out = Keys::new();
    for chord in chords.iter().filter(|c| c.len() >= 2) {
        for (group, held) in held_by_group(snap, chord, None) {
            if held.len() < chord.len() { continue; }
            let shortcut_too = targets.iter().any(|&(s, f)| s.as_ref().is_some_and(|s| {
                s.combo.iter().any(|p| chord.contains(p))
                    && held_by_group(snap, &s.combo, f).get(group).is_some_and(|h| h.len() >= s.combo.len())
            }));
            if shortcut_too { continue; }
            for ((dev, pin), val) in snap {
                if chord_group(dev) == group && device_eligible(dev, None)
                    && matches!(val, Signal::Bool(true)) && chord.contains(pin)
                {
                    with_hat(snap, dev, pin, &mut out);
                }
            }
        }
    }
    out
}

/// [`owned_pins`] with the patch's own leader chords. While a leader some shortcut leads
/// with is held, the rest of a patch chord of it is withheld too, so its other button never
/// reaches the game alone; once the whole chord is held (`patch_held`), all of it goes to
/// the patch, whose card takes it.
fn owned_with_patch(
    snap: &SignalMap,
    targets: &[Target],
    prev: &HashSet<(String, String)>,
    claims: &NavClaims,
    chords: &[Vec<String>],
    patch_held: &Keys,
) -> HashSet<(String, String)> {
    let mut out = owned_pins(snap, targets, prev, claims);
    for chord in chords.iter().filter(|c| c.len() >= 2) {
        let Some(leader) = chord.iter().find(|p| LEADER_PINS.contains(&p.as_str())) else { continue };
        if !targets.iter().any(|&(s, _)| s.as_ref().is_some_and(|s| s.combo.contains(leader))) {
            continue; // a leader no shortcut uses isn't withheld at all
        }
        let leading: HashSet<&str> = snap.iter()
            .filter(|((dev, pin), val)| pin == leader && device_eligible(dev, None) && matches!(val, Signal::Bool(true)))
            .map(|((dev, _), _)| chord_group(dev))
            .collect();
        for (dev, pin) in snap.keys() {
            if leading.contains(chord_group(dev)) && chord.contains(pin) && !claims.claims(dev, pin) {
                with_hat(snap, dev, pin, &mut out);
            }
        }
    }
    out.retain(|k| !patch_held.contains(k));
    out
}

/// Hold-back/replay state of one leader button on one controller group.
#[derive(Default)]
struct LeaderHold {
    /// Held at the last poll.
    held: bool,
    /// A shortcut used this hold, so the game doesn't get it.
    used: bool,
    /// The leader keys pressed during this hold — where a replay goes.
    keys: Keys,
    /// A replay waiting out a double-tap window: when it starts, and where.
    pending: Option<(Instant, Keys)>,
    /// A replay on the game's side right now: until when, and where.
    playing: Option<(Instant, Keys)>,
}

/// Hold-back/replay for the leaders. A leader is always withheld from the game
/// ([`owned_pins`]); this decides when the game gets it back as a tap.
///
/// A hold is USED when, between its press and release, a shortcut containing
/// the leader fired, or a multi-button shortcut containing it was fully held on
/// that controller (that covers a cancelled long-press too — the larger chord
/// took it). An unused hold is replayed as a [`REPLAY_PULSE`] tap on release.
/// A double-tap shortcut on the leader alone delays the replay by its gap, and
/// a new press inside that window drops it: that tap was the double's first.
#[derive(Default)]
struct Leaders {
    holds: HashMap<(String, &'static str), LeaderHold>,
}

impl Leaders {
    /// Advance one poll. `fired[i]` = `targets[i]` fired this poll. Returns the
    /// leader keys the game should see pressed right now.
    #[cfg(test)]
    fn update(
        &mut self,
        snap: &SignalMap,
        targets: &[Target],
        fired: &[bool],
        home_exclusive: bool,
        now: Instant,
    ) -> Keys {
        self.update_with(snap, targets, fired, home_exclusive, now, &Keys::new())
    }

    /// [`Self::update`], where a patch chord held whole (`patch_held`, see
    /// [`patch_chords_held`]) uses its leader too: the patch's card took it.
    fn update_with(
        &mut self,
        snap: &SignalMap,
        targets: &[Target],
        fired: &[bool],
        home_exclusive: bool,
        now: Instant,
        patch_held: &Keys,
    ) -> Keys {
        let mut out = Keys::new();
        for &leader in LEADER_PINS {
            let with_leader: Vec<(usize, &ShortcutSpec, Option<&HashSet<String>>)> = targets.iter()
                .enumerate()
                .filter_map(|(i, &(s, f))| s.as_ref().map(|s| (i, s, f)))
                .filter(|(_, s, _)| s.combo.iter().any(|p| p == leader))
                .collect();
            if with_leader.is_empty() {
                // No longer a shortcut button: it isn't held back either.
                self.holds.retain(|(_, l), _| *l != leader);
                continue;
            }
            let fired_any = with_leader.iter().any(|&(i, _, _)| fired[i]);
            let double_wait = with_leader.iter()
                .filter(|(_, s, _)| s.mode == "double" && s.combo.len() == 1)
                .map(|(_, s, _)| Duration::from_millis(s.gap_ms.max(0.0) as u64))
                .max()
                .unwrap_or_default();

            let mut pressed: HashMap<String, Keys> = HashMap::new();
            for ((dev, pin), val) in snap.iter() {
                if pin != leader || !matches!(val, Signal::Bool(true)) { continue; }
                if !with_leader.iter().any(|&(_, _, f)| device_eligible(dev, f)) { continue; }
                pressed.entry(chord_group(dev).to_string()).or_default()
                    .insert((dev.clone(), pin.clone()));
            }
            let chord_held_on = |group: &str| with_leader.iter()
                .filter(|(_, s, _)| s.combo.len() > 1)
                .any(|(_, s, f)| held_by_group(snap, &s.combo, *f)
                    .get(group).map_or(false, |h| h.len() >= s.combo.len()));

            let mut groups: HashSet<String> = pressed.keys().cloned().collect();
            groups.extend(self.holds.keys().filter(|(_, l)| *l == leader).map(|(g, _)| g.clone()));
            for group in groups {
                let h = self.holds.entry((group.clone(), leader)).or_default();
                let now_pressed = pressed.remove(&group);
                let held = now_pressed.is_some();
                if held && !h.held {
                    h.used = false;
                    h.keys.clear();
                    h.pending = None;
                }
                if let Some(keys) = now_pressed { h.keys.extend(keys); }
                let patch_took = patch_held.iter().any(|(d, p)| p == leader && chord_group(d) == group);
                if (held || h.held) && (fired_any || chord_held_on(&group) || patch_took) {
                    h.used = true;
                }
                if !held && h.held && !h.used && !(leader == "btn_guide" && home_exclusive) {
                    h.pending = Some((now + double_wait, std::mem::take(&mut h.keys)));
                }
                h.held = held;
                if h.pending.as_ref().map_or(false, |(at, _)| *at <= now) {
                    let (_, keys) = h.pending.take().unwrap();
                    h.playing = Some((now + REPLAY_PULSE, keys));
                }
                if let Some((until, keys)) = &h.playing {
                    if *until > now { out.extend(keys.iter().cloned()); } else { h.playing = None; }
                }
            }
        }
        self.holds.retain(|_, h| h.held || h.pending.is_some() || h.playing.is_some());
        out
    }
}

pub fn spawn_chord_watcher(
    config: Arc<RwLock<ChordWatchConfig>>,
    toggles: ShortcutToggles,
    // Devices currently selected for UI navigation, republished by the UI each
    // frame. Consulted only when `nav_only` is set.
    nav_devices: Arc<RwLock<HashSet<String>>>,
    // Each pad's calibration, republished by the UI when it changes: a shortcut with a
    // trigger in it presses where the trigger is calibrated to (`calibrated_triggers`).
    pad_cals: Arc<RwLock<HashMap<String, flexinput_engine::eval::PadCalibration>>>,
    // The buttons the widget being worked in uses, on the nav pads: left to it. See
    // [`NavClaims`].
    nav_claims: Arc<RwLock<NavClaims>>,
    proc_device_signals: flexinput_engine::ArcSignals,
    // Where the owned buttons are published: the engine blocks them from the
    // game, gamepad nav masks them. See [`owned_pins`].
    owned_out: flexinput_engine::UiSourceBlock,
    // Leader taps being replayed: the engine shows the game these as pressed.
    // See [`Leaders`].
    replay_out: flexinput_engine::UiSourceBlock,
) {
    std::thread::Builder::new()
        .name("gamepad-shortcut-watcher".into())
        .spawn(move || {
            let started_at = Instant::now();
            let mut watches: [TargetWatch; 9] = Default::default();
            let mut owned: Keys = Keys::new();
            let mut leaders = Leaders::default();
            let mut replay: Keys = Keys::new();
            let mut crossings: HashMap<String, [flexinput_core::automap::TriggerCrossing; 2]> = HashMap::new();

            loop {
                let cfg = config.read().map(|c| c.clone()).unwrap_or_default();

                // Snapshot the signal map. With the ArcSwap publish model the
                // load is a refcount bump and iteration walks the snapshot
                // without contending the I/O thread.
                let raw = proc_device_signals.load_full();

                // The four window shortcuts restrict to the nav-selected pads
                // when nav-only is on; the config, phase and mappings chords always
                // fire from any (each is summonable mid-game, which is the point of
                // it being over the game at all).
                let nav_set = nav_devices.read().map(|s| s.clone()).unwrap_or_default();
                let window_filter = if cfg.nav_only { Some(&nav_set) } else { None };

                let targets: [Target; 9] = [
                    (&cfg.seethrough, window_filter),
                    (&cfg.panic, window_filter),
                    (&cfg.overlay, window_filter),
                    (&cfg.pin, window_filter),
                    (&cfg.config, None),
                    (&cfg.phase, None),
                    (&cfg.mappings, None),
                    (&cfg.tab_prev, window_filter),
                    (&cfg.tab_next, window_filter),
                ];
                let flags = [&toggles.seethrough, &toggles.panic, &toggles.overlay,
                    &toggles.pin, &toggles.config, &toggles.phase, &toggles.mappings,
                    &toggles.tab_prev, &toggles.tab_next];
                // The tab shortcuts step: a short refractory, so a run of presses steps on.
                // They stay the last two slots (and the new mappings chord goes in before them),
                // so the pinned Linux case below keeps its index as the array grows.
                let refractory: [u64; 9] = std::array::from_fn(|i|
                    if i >= 7 { TAB_REFRACTORY_MS } else { TOGGLE_REFRACTORY_MS });
                let combos: [Option<&[String]>; 9] = targets.map(|(s, _)|
                    s.as_ref().map(|s| s.combo.as_slice()).filter(|c| !c.is_empty()));
                // A shortcut with a trigger in it reads the trigger where its calibration
                // presses it; the rest read the snapshot as it is.
                let uses_triggers = combos.iter().flatten()
                    .any(|c| c.iter().any(|p| TRIGGER_BUTTONS.iter().any(|(_, b)| b == p)));
                let calibrated;
                let snap: &SignalMap = if uses_triggers {
                    let cals = pad_cals.read().map(|c| c.clone()).unwrap_or_default();
                    calibrated = calibrated_triggers(&raw, &cals, &mut crossings, POLL_INTERVAL.as_secs_f32());
                    &calibrated
                } else {
                    &raw
                };
                // The widget being worked in keeps its buttons: on the nav pads they read as
                // unpressed here. (After the triggers are worked out, which reads the analog.)
                let claims = nav_claims.read().map(|c| c.clone()).unwrap_or_default();
                let masked;
                let snap: &SignalMap = if claims.pins.is_empty() || claims.devices.is_empty() {
                    snap
                } else {
                    masked = unclaimed(snap, &claims);
                    &masked
                };
                let held: [bool; 9] = std::array::from_fn(|i| combos[i]
                    .map_or(false, |c| combo_held(&snap, c, targets[i].1)));

                let mut fired = [false; 9];
                // Slot 3 is the pin's, ahead of where the new mappings chord went in.
                #[cfg(target_os = "linux")]
                let pin_raised_before = watches[3].last_toggle;
                for i in 0..targets.len() {
                    let mut superset_assigned = false;
                    let mut superset_held = false;
                    if let Some(small) = combos[i] {
                        for j in (0..targets.len()).filter(|&j| j != i) {
                            if combos[j].map_or(false, |big| strict_superset(big, small)) {
                                superset_assigned = true;
                                superset_held |= held[j];
                            }
                        }
                    }
                    fired[i] = service_target(&mut watches[i], targets[i].0, flags[i], held[i],
                        superset_assigned, superset_held, started_at, refractory[i]);
                }
                // Linux: a minimized window's UI thread can sit idle until it is
                // shown again (Wayland stops its frames), so the pin also goes to
                // KWin from here. The UI applies the same state when it next
                // runs, which KWin is spared.
                #[cfg(target_os = "linux")]
                if watches[3].last_toggle != pin_raised_before {
                    crate::kwin::toggle_pin();
                }

                // The leader stays in `owned` while it's replayed; the engine
                // lets a replayed key through its shortcut block.
                // The patch's own Home / Capture chords held whole go to the patch.
                let patch_held = patch_chords_held(snap, &cfg.patch_chords, &targets);
                let now_replay = leaders.update_with(&snap, &targets, &fired,
                    cfg.home_exclusive, Instant::now(), &patch_held);
                let now_owned = owned_with_patch(snap, &targets, &owned, &claims, &cfg.patch_chords, &patch_held);
                if now_replay != replay {
                    if let Ok(mut g) = replay_out.write() {
                        *g = now_replay.clone();
                    }
                    replay = now_replay;
                }
                if now_owned != owned {
                    if let Ok(mut g) = owned_out.write() {
                        *g = now_owned.clone();
                    }
                    owned = now_owned;
                }

                std::thread::sleep(POLL_INTERVAL);
            }
        })
        .expect("failed to spawn gamepad-shortcut-watcher thread");
}

#[cfg(test)]
mod chord_tests {
    use super::*;

    fn snap(entries: &[(&str, &str, bool)]) -> SignalMap {
        entries
            .iter()
            .map(|(d, p, v)| ((d.to_string(), p.to_string()), Signal::Bool(*v)))
            .collect()
    }

    fn combo(pins: &[&str]) -> Vec<String> {
        pins.iter().map(|s| s.to_string()).collect()
    }

    /// ⛔ A chord spanning the two halves of one grip must fire.
    ///
    /// Home is on the right half; almost anything worth pairing it with is on
    /// the left. Requiring a single device meant these chords could never fire,
    /// and produced no diagnostic of any kind — the shortcut was simply inert.
    #[test]
    fn a_chord_across_the_halves_of_one_grip_fires() {
        let s = snap(&[
            ("jc2:joycon2_r:aabb", "btn_guide", true),
            ("jc2:joycon2_l:ccdd", "btn_back", true),
        ]);
        assert!(combo_held(&s, &combo(&["btn_guide", "btn_back"]), None));
    }

    /// The same for the original Joy-Con, read through SDL — but not with a
    /// Joy-Con 2 half, which is another grip.
    #[test]
    fn a_chord_across_original_joycon_halves_fires() {
        let s = snap(&[
            ("sdl:joycon_r:98b6e9a1b2c4", "btn_guide", true),
            ("sdl:joycon_l:98b6e9a1b2c3", "btn_back", true),
        ]);
        assert!(combo_held(&s, &combo(&["btn_guide", "btn_back"]), None));
        let mixed = snap(&[
            ("sdl:joycon_r:98b6e9a1b2c4", "btn_guide", true),
            ("jc2:joycon2_l:ccdd", "btn_back", true),
        ]);
        assert!(!combo_held(&mixed, &combo(&["btn_guide", "btn_back"]), None));
    }

    /// …and it still must not fire from one half alone.
    #[test]
    fn one_half_alone_does_not_satisfy_a_two_button_chord() {
        let s = snap(&[("jc2:joycon2_r:aabb", "btn_guide", true)]);
        assert!(!combo_held(&s, &combo(&["btn_guide", "btn_back"]), None));
    }

    /// ⛔ The SAME button id held on two grouped devices is one button, not
    /// two.
    ///
    /// Grouping means a tally of HITS would let one button pressed on both
    /// halves satisfy a two-button chord. Counting distinct ids is what stops
    /// that. The Joy-Con halves happen to share no button id today — the rail
    /// buttons take per-side paddle ids — but the grouping is what makes this
    /// reachable at all, so the rule belongs with it rather than with whichever
    /// pin list happens to overlap.
    #[test]
    fn the_same_button_on_two_grouped_devices_is_not_two_buttons() {
        let s = snap(&[
            ("jc2:joycon2_l:ccdd", "btn_guide", true),
            ("jc2:joycon2_r:aabb", "btn_guide", true),
        ]);
        assert!(!combo_held(&s, &combo(&["btn_guide", "btn_back"]), None));
    }

    /// ⛔ Two separate pads must still not jointly fire a chord — that is the
    /// rule the grouping had to be careful not to dissolve.
    #[test]
    fn two_different_controllers_still_cannot_share_a_chord() {
        let s = snap(&[
            ("gilrs:xinput:0", "btn_guide", true),
            ("gilrs:xinput:1", "btn_back", true),
        ]);
        assert!(!combo_held(&s, &combo(&["btn_guide", "btn_back"]), None));
    }

    fn spec(pins: &[&str], mode: &str) -> Option<ShortcutSpec> {
        Some(ShortcutSpec { combo: combo(pins), mode: mode.into(), gap_ms: 1.0 })
    }

    /// Past the startup grace, so only the rules under test decide.
    fn long_ago() -> Instant {
        Instant::now() - Duration::from_secs(10)
    }

    /// ⛔ Home long-press must not fire when Home was the first half of
    /// Home+D-pad — the reported bug: holding long enough did both.
    #[test]
    fn a_larger_chord_cancels_the_long_press_inside_it() {
        let (mut tw, flag, t0) = (TargetWatch::default(), AtomicBool::new(false), long_ago());
        let home = spec(&["btn_guide"], "long");
        service_target(&mut tw, &home, &flag, true, true, false, t0, TOGGLE_REFRACTORY_MS);
        service_target(&mut tw, &home, &flag, true, true, true, t0, TOGGLE_REFRACTORY_MS);
        std::thread::sleep(Duration::from_millis(5));
        // D-pad let go, Home still held past the threshold: still the chord's.
        service_target(&mut tw, &home, &flag, true, true, false, t0, TOGGLE_REFRACTORY_MS);
        assert!(!flag.load(Ordering::Relaxed));
        // A fresh hold of Home alone works again.
        service_target(&mut tw, &home, &flag, false, true, false, t0, TOGGLE_REFRACTORY_MS);
        service_target(&mut tw, &home, &flag, true, true, false, t0, TOGGLE_REFRACTORY_MS);
        std::thread::sleep(Duration::from_millis(5));
        service_target(&mut tw, &home, &flag, true, true, false, t0, TOGGLE_REFRACTORY_MS);
        assert!(flag.load(Ordering::Relaxed));
    }

    /// An `On press` shortcut with a larger chord built on it waits for the
    /// release, and fires there only when the larger chord never happened.
    #[test]
    fn an_on_press_subset_fires_on_release_unless_the_larger_chord_happened() {
        let (mut tw, flag, t0) = (TargetWatch::default(), AtomicBool::new(false), long_ago());
        let home = spec(&["btn_guide"], "down");
        service_target(&mut tw, &home, &flag, true, true, false, t0, TOGGLE_REFRACTORY_MS);
        assert!(!flag.load(Ordering::Relaxed), "must not fire at the press edge");
        service_target(&mut tw, &home, &flag, false, true, false, t0, TOGGLE_REFRACTORY_MS);
        assert!(flag.load(Ordering::Relaxed));

        let (mut tw, flag) = (TargetWatch::default(), AtomicBool::new(false));
        service_target(&mut tw, &home, &flag, true, true, false, t0, TOGGLE_REFRACTORY_MS);
        service_target(&mut tw, &home, &flag, true, true, true, t0, TOGGLE_REFRACTORY_MS);
        service_target(&mut tw, &home, &flag, false, true, false, t0, TOGGLE_REFRACTORY_MS);
        assert!(!flag.load(Ordering::Relaxed));
    }

    /// Without a larger chord around, `On press` still fires at the press.
    #[test]
    fn an_on_press_shortcut_with_nothing_larger_fires_at_the_press() {
        let (mut tw, flag, t0) = (TargetWatch::default(), AtomicBool::new(false), long_ago());
        service_target(&mut tw, &spec(&["btn_guide"], "down"), &flag, true, false, false, t0, TOGGLE_REFRACTORY_MS);
        assert!(flag.load(Ordering::Relaxed));
    }

    fn key(d: &str, p: &str) -> (String, String) {
        (d.to_string(), p.to_string())
    }

    /// The leader is withheld outright; while it's held its chord's other
    /// buttons are too (hat included), and each stays owned until released.
    #[test]
    fn a_held_leader_owns_its_chord_until_each_button_is_released() {
        let pin = spec(&["btn_guide", "dpad_up"], "down");
        let targets: [Target; 1] = [(&pin, None)];
        let pad = "gilrs:switch:0";
        let mut s = snap(&[(pad, "btn_guide", false), (pad, "dpad_up", false), (pad, "btn_south", false)]);
        s.insert(key(pad, "dpad"), Signal::Vec2(Default::default()));

        let idle = owned_pins(&s, &targets, &HashSet::new(), &NavClaims::default());
        assert_eq!(idle, HashSet::from([key(pad, "btn_guide")]));

        s.insert(key(pad, "btn_guide"), Signal::Bool(true));
        let leading = owned_pins(&s, &targets, &idle, &NavClaims::default());
        assert!(leading.contains(&key(pad, "dpad_up")), "D-pad owned before it's pressed");
        assert!(leading.contains(&key(pad, "dpad")), "hat follows the digital direction");
        assert!(!leading.contains(&key(pad, "btn_south")));

        // Home let go first, D-pad still held: still withheld.
        s.insert(key(pad, "dpad_up"), Signal::Bool(true));
        s.insert(key(pad, "btn_guide"), Signal::Bool(false));
        let trailing = owned_pins(&s, &targets, &leading, &NavClaims::default());
        assert!(trailing.contains(&key(pad, "dpad_up")));

        s.insert(key(pad, "dpad_up"), Signal::Bool(false));
        assert_eq!(owned_pins(&s, &targets, &trailing, &NavClaims::default()), idle);
    }

    /// A card on Home + B with Home leading a shortcut: while Home is held B is withheld
    /// with it, so B never reaches the game alone; once both are held they go to the
    /// patch, whose card takes them, and the Home press isn't replayed on release.
    #[test]
    fn a_patch_chord_on_a_leader_reaches_the_patch() {
        let pin = spec(&["btn_guide", "dpad_up"], "down");
        let targets: [Target; 1] = [(&pin, None)];
        let pad = PAD;
        let chords = vec![combo(&["btn_guide", "btn_south"])];
        let mut s = snap(&[(pad, "btn_guide", true), (pad, "dpad_up", false), (pad, "btn_south", false)]);
        let held = patch_chords_held(&s, &chords, &targets);
        let leading = owned_with_patch(&s, &targets, &HashSet::new(), &NavClaims::default(), &chords, &held);
        assert!(leading.contains(&key(pad, "btn_guide")) && leading.contains(&key(pad, "btn_south")),
            "Home held: B withheld with it, so it can't reach the game alone");
        s.insert(key(pad, "btn_south"), Signal::Bool(true));
        let held = patch_chords_held(&s, &chords, &targets);
        assert_eq!(held, HashSet::from([key(pad, "btn_guide"), key(pad, "btn_south")]));
        let whole = owned_with_patch(&s, &targets, &leading, &NavClaims::default(), &chords, &held);
        assert!(!whole.contains(&key(pad, "btn_guide")) && !whole.contains(&key(pad, "btn_south")),
            "the whole chord goes to the patch: {whole:?}");
        // The shortcut over Home + D-pad held instead wins.
        let mut both = s.clone();
        both.insert(key(pad, "btn_south"), Signal::Bool(false));
        both.insert(key(pad, "dpad_up"), Signal::Bool(true));
        assert!(patch_chords_held(&both, &chords, &targets).is_empty());
        // No replay of the Home press the card used.
        let mut l = Leaders::default();
        let t0 = Instant::now();
        l.update_with(&home(true, false), &targets, &[false], false, t0, &Keys::new());
        l.update_with(&s, &targets, &[false], false, t0 + Duration::from_millis(30), &held);
        let after = l.update_with(&home(false, false), &targets, &[false], false, t0 + Duration::from_millis(60), &Keys::new());
        assert!(after.is_empty(), "the card used it");
    }

    /// A shortcut with a trigger in it presses where the trigger is calibrated to, not where
    /// the pad's own flag says - which can be at the first touch of the trigger.
    #[test]
    fn a_shortcut_trigger_presses_at_its_calibrated_point() {
        let pad = "gilrs:ds4:0";
        let mut cals = HashMap::new();
        let params: HashMap<String, serde_json::Value> =
            serde_json::from_value(serde_json::json!({ "ltrig_digital_threshold": 0.5 })).unwrap();
        cals.insert(pad.to_string(), flexinput_engine::eval::PadCalibration::from_params(&params));
        let mut crossings = HashMap::new();
        let mut s = SignalMap::new();
        s.insert(key(pad, "btn_lt_dig"), Signal::Bool(true));
        s.insert(key(pad, "left_trigger"), Signal::Float(0.3));
        let out = calibrated_triggers(&s, &cals, &mut crossings, 0.033);
        assert_eq!(out.get(&key(pad, "btn_lt_dig")), Some(&Signal::Bool(false)), "short of the point");
        s.insert(key(pad, "left_trigger"), Signal::Float(0.6));
        let out = calibrated_triggers(&s, &cals, &mut crossings, 0.033);
        assert_eq!(out.get(&key(pad, "btn_lt_dig")), Some(&Signal::Bool(true)), "past it");
    }

    /// Mic-mute may bind alone but games bind it natively: it's no leader, so
    /// it isn't withheld while idle and never replayed.
    #[test]
    fn mic_mute_is_not_held_back() {
        let mic = spec(&["btn_mute"], "long");
        let targets: [Target; 1] = [(&mic, None)];
        let s = snap(&[("gilrs:ps5:0", "btn_mute", false)]);
        assert!(owned_pins(&s, &targets, &HashSet::new(), &NavClaims::default()).is_empty());
    }

    const PAD: &str = "gilrs:switch:0";

    fn home(pressed: bool, dpad: bool) -> SignalMap {
        snap(&[(PAD, "btn_guide", pressed), (PAD, "dpad_up", dpad)])
    }

    /// Run `Leaders` over `(snapshot, fired, ms since start)` polls; returns
    /// whether Home was being replayed after each one.
    fn replays(targets: &[Target], exclusive: bool, polls: &[(SignalMap, bool, u64)]) -> Vec<bool> {
        let mut l = Leaders::default();
        let t0 = Instant::now();
        polls.iter().map(|(s, fired, ms)| {
            let fired = vec![*fired; targets.len()];
            let out = l.update(s, targets, &fired, exclusive, t0 + Duration::from_millis(*ms));
            out.contains(&key(PAD, "btn_guide"))
        }).collect()
    }

    /// A Home tap no shortcut used reaches the game on release, as a tap.
    #[test]
    fn an_unused_home_press_is_replayed_as_a_tap() {
        let cfg = spec(&["btn_guide"], "long");
        let targets: [Target; 1] = [(&cfg, None)];
        let r = replays(&targets, false, &[
            (home(true, false), false, 0),
            (home(false, false), false, 50),
            (home(false, false), false, 100),
            (home(false, false), false, 50 + REPLAY_PULSE.as_millis() as u64),
        ]);
        assert_eq!(r, [false, true, true, false]);
    }

    /// …but not when a shortcut used it, or when Home is FlexInput's only.
    #[test]
    fn a_used_or_exclusive_home_press_is_not_replayed() {
        let cfg = spec(&["btn_guide"], "long");
        let pin = spec(&["btn_guide", "dpad_up"], "down");
        let targets: [Target; 2] = [(&cfg, None), (&pin, None)];
        // The long-press fired.
        let fired = replays(&targets, false, &[
            (home(true, false), false, 0),
            (home(true, false), true, 600),
            (home(false, false), false, 650),
        ]);
        // Home+D-pad was held: the pin chord took it, whatever fired.
        let chorded = replays(&targets, false, &[
            (home(true, false), false, 0),
            (home(true, true), false, 50),
            (home(false, false), false, 100),
        ]);
        let exclusive = replays(&targets, true, &[
            (home(true, false), false, 0),
            (home(false, false), false, 50),
        ]);
        assert!(!fired.contains(&true) && !chorded.contains(&true) && !exclusive.contains(&true));
    }

    /// A double-tap shortcut on Home delays the replay by its gap, and a
    /// second press inside it means the first tap was the double's.
    #[test]
    fn a_double_tap_shortcut_holds_the_replay_for_its_gap() {
        let dbl = Some(ShortcutSpec { combo: combo(&["btn_guide"]), mode: "double".into(), gap_ms: 300.0 });
        let targets: [Target; 1] = [(&dbl, None)];
        let single = replays(&targets, false, &[
            (home(true, false), false, 0),
            (home(false, false), false, 50),
            (home(false, false), false, 200),
            (home(false, false), false, 360),
        ]);
        assert_eq!(single, [false, false, false, true]);
        let double = replays(&targets, false, &[
            (home(true, false), false, 0),
            (home(false, false), false, 50),
            (home(true, false), true, 150),
            (home(false, false), false, 200),
            (home(false, false), false, 600),
        ]);
        assert!(!double.contains(&true));
    }

    /// An ordinary-button chord has no leader: nothing is owned until the
    /// whole combo is held.
    #[test]
    fn an_ordinary_chord_owns_its_buttons_only_once_complete() {
        let both = spec(&["btn_lb", "btn_rb"], "long");
        let targets: [Target; 1] = [(&both, None)];
        let s = snap(&[("gilrs:xinput:0", "btn_lb", true), ("gilrs:xinput:0", "btn_rb", false)]);
        assert!(owned_pins(&s, &targets, &HashSet::new(), &NavClaims::default()).is_empty());
        let s = snap(&[("gilrs:xinput:0", "btn_lb", true), ("gilrs:xinput:0", "btn_rb", true)]);
        assert_eq!(owned_pins(&s, &targets, &HashSet::new(), &NavClaims::default()).len(), 2);
    }

    /// A single ordinary pad holding both buttons fires, as it always did.
    #[test]
    fn one_ordinary_pad_holding_both_still_fires() {
        let s = snap(&[
            ("gilrs:xinput:0", "btn_guide", true),
            ("gilrs:xinput:0", "btn_back", true),
        ]);
        assert!(combo_held(&s, &combo(&["btn_guide", "btn_back"]), None));
    }

    /// The widget being worked in keeps its buttons: Home + D-pad up (the info overlay's
    /// default) doesn't fire from a nav pad whose D-pad the widget is stepping with, and
    /// doesn't take the D-pad from it - while the same chord on another pad still does.
    #[test]
    fn a_shortcut_stands_aside_for_the_buttons_the_widget_uses() {
        let nav = "gilrs:ds4:1";
        let other = "gilrs:ds4:2";
        let s = snap(&[
            (nav, "btn_guide", true), (nav, "dpad_up", true),
            (other, "btn_guide", true), (other, "dpad_up", true),
        ]);
        let claims = NavClaims {
            devices: [nav.to_string()].into_iter().collect(),
            pins: ["dpad_up".to_string(), "btn_south".to_string()].into_iter().collect(),
        };
        let chord = combo(&["btn_guide", "dpad_up"]);
        let only = |dev: &str| -> HashSet<String> { [dev.to_string()].into_iter().collect() };
        let left = unclaimed(&s, &claims);
        assert!(!combo_held(&left, &chord, Some(&only(nav))), "it fired on the nav pad");
        assert!(combo_held(&left, &chord, Some(&only(other))), "and not on another");
        let spec = Some(ShortcutSpec { combo: chord.clone(), mode: "down".into(), gap_ms: 200.0 });
        let targets: [Target; 1] = [(&spec, None)];
        let owned = owned_pins(&left, &targets, &HashSet::new(), &claims);
        assert!(!owned.contains(&(nav.to_string(), "dpad_up".to_string())), "it took the widget's D-pad");
        assert!(owned.contains(&(nav.to_string(), "btn_guide".to_string())), "Home is still held back");
        assert!(owned.contains(&(other.to_string(), "dpad_up".to_string())), "the other pad's chord owns its D-pad");
        // Nothing claimed: as before.
        assert!(combo_held(&unclaimed(&s, &NavClaims::default()), &chord, Some(&only(nav))));
    }
}
