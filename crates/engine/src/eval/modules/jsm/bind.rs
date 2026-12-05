//! The button side of a JSM config at run time: which binding a press picks,
//! which of its keys fire when, and what ends up held.
//!
//! JSM's press model, as its README documents it and its graph draws it:
//!
//! ```text
//!       hold           turbo period                a tap is shorter
//!        v                  v                      than the hold time
//! ___|---|---|---|---|---|---|--|________|---|_______________
//!    a   b   c   c   c   c   c  d        a   d
//!                               \_ hold release   \_ tap fires here, 40 ms long
//! a start press \   b hold press _   c turbo +   d release press /
//! ```
//!
//! On top of that a press has to decide WHICH binding it belongs to: the top of
//! the chord stack, a double press, a simultaneous pair, a diagonal group, or
//! the button's own binding. That decision happens once, when the button goes
//! down (except for a simultaneous press, which waits out its window first, and
//! a chord line's `~` wait, FlexInput's own, which can hold it back too).
//!
//! The top of the stack is JSM's rule: of the held chords binding the button,
//! the one pressed last. A chord line's rank (`ZR,E:0`, FlexInput's own) goes
//! over that — see [`standing`] — and with no ranks it is JSM's rule exactly.

use std::collections::{HashMap, HashSet};

use super::names::{Btn, GyroAction, Out};
use super::parse::{standing, ActionMod, Binding, Compiled, EventMod, Timings, Trigger};

/// A moment on the runtime's clock, in seconds since the config was compiled.
///
/// `f64`, never `f32`: the clock adds one tick at a time, and an `f32` this
/// far from zero can't hold a step that small. At 8 kHz it ran double speed
/// after about half an hour and stopped dead after about an hour (2.3 h and
/// 4.5 h at the default 2 kHz) — every hold waiting for a time that never
/// came, every tap's key down for good. `f64` keeps a tick for longer than a
/// session lasts.
type Secs = f64;

/// How long a tap's key stays down (JSM's `MAGIC_TAP_DURATION`), and how long an
/// instant press stays down (`MAGIC_INSTANT_DURATION`). Gyro actions and
/// calibration hold far longer (`MAGIC_EXTENDED_TAP_DURATION`).
const TAP_HOLD: Secs = 0.040;
const INSTANT_HOLD: Secs = 0.040;
const EXTENDED_TAP_HOLD: Secs = 0.500;

/// What one press of a button is doing.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Role {
    Idle,
    /// Down, waiting to see whether a simultaneous partner joins in time.
    WaitSim {
        until: Secs,
    },
    /// Down, its binding held back by a chord line's `~` (FlexInput's own):
    /// either a chord that could still come and win it (`ZR,E~40` — E waits for
    /// ZR), or its own binding waiting to see whether it gets used as a chord
    /// (`ZR~40,E` — ZR waits for E). How long is worked out again each tick from
    /// when it went down (`BtnRun::since`), in `settle`.
    WaitChord,
    /// Down and driving press `usize`.
    Active(usize),
    /// Down, but another button's pair press (simultaneous or diagonal) owns it.
    Follower(usize),
    /// Down, its own binding skipped: it was used as a chord inside the time
    /// its `~` gave it (`ZR~40,E`). Nothing more until it lets go.
    Spent,
}

impl Default for Role {
    fn default() -> Self {
        Role::Idle
    }
}

#[derive(Default)]
struct BtnRun {
    down: bool,
    role: Role,
    /// When it last went down. A `~` wait counts from here, and so does the
    /// press it ends up starting — a tap held back for a chord is still a tap.
    since: Secs,
    /// Until when a press of this button would be its double press. Set as a
    /// press of its own binding ends, JSM's way: a tap counts the window from
    /// its release (it is held back for that long, `pending_tap`), a press held
    /// past the hold time from its start — so with the default timings only a
    /// tap leads to a double press. Measuring from the press start for a tap
    /// too left a normal double tap 50–70 ms for the gap where JSM gives 150.
    double_until: Option<Secs>,
    /// A tap held back to see whether a second press turns it into a double
    /// press: (binding, when to give up waiting).
    pending_tap: Option<(usize, Secs)>,
}

/// An active press: a binding, and how far through it we are.
struct Press {
    binding: usize,
    owner: Btn,
    /// The buttons this press rides on: the other end of a simultaneous pair,
    /// the rest of a diagonal. Empty for a single button, a double press and a
    /// chord — a chord's buttons keep their own roles, and releasing one leaves
    /// the pressed button's binding alone, as JSM's stack does.
    members: Vec<Btn>,
    start: Secs,
    hold_fired: bool,
    turbo_next: Secs,
    /// Pins this press is holding down, so they release when it ends.
    held: Vec<String>,
    /// Released already: its keys are up and it fires nothing more.
    ended: bool,
}

/// A pin driven for a while rather than held: a tap, an instant press, a turbo
/// pulse, a scroll notch.
struct Timed {
    pin: String,
    until: Secs,
}

/// Everything the config asks for right now.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Outputs {
    /// Pins to drive true this tick.
    pub pins: HashSet<String>,
    /// Gyro actions asserted this tick (phase 3 acts on them).
    pub gyro: HashSet<GyroAction>,
    /// Console commands fired this tick (phase 8 runs them).
    pub commands: Vec<String>,
    /// Quoted settings fired this tick (`S = "GYRO_SENS = 2"`), as (name, value),
    /// in the order they fired. `eval.rs` keeps them in force from then on.
    pub settings: Vec<(String, String)>,
    /// Rumble asked for by a binding, as (strong, weak) — phase 7 sends it.
    pub rumble: Option<(f32, f32)>,
    /// A binding asked to switch to this tab (JSM: load that config file).
    pub layer: Option<String>,
    /// A binding asked for `RESET_MAPPINGS`.
    pub reset: bool,
    /// Turns bindings fired this tick (`FLICK_R90`), as (degrees, own time).
    pub flicks: Vec<(f32, Option<f32>)>,
}

/// The run-time state of one JSM Config node.
pub struct Runtime {
    t: Secs,
    buttons: HashMap<Btn, BtnRun>,
    presses: Vec<Press>,
    /// Chord buttons currently held, oldest first — the latest chord wins.
    chords: Vec<Btn>,
    /// Pins held by a toggle (`^`), until toggled off again.
    toggles: HashSet<String>,
    timed: Vec<Timed>,
    /// Pins held by active presses, ref-counted so two bindings on one pin don't
    /// release it early.
    held: HashMap<String, u32>,
    out: Outputs,
}

impl Default for Runtime {
    fn default() -> Self {
        Runtime {
            t: 0.0,
            buttons: HashMap::new(),
            presses: Vec::new(),
            chords: Vec::new(),
            toggles: HashSet::new(),
            timed: Vec::new(),
            held: HashMap::new(),
            out: Outputs::default(),
        }
    }
}

impl Runtime {
    /// The chords held right now, oldest first — what a modeshift resolves
    /// against (`parse::resolve`).
    pub fn chords(&self) -> &[Btn] {
        &self.chords
    }

    /// Which buttons are holding each held pin, and through which binding, for
    /// a pin that takes its value from the button rather than just being on
    /// (`ZL = MIDI_CC7`: the pull IS the value). Only pins a live press holds; a
    /// tap, a toggle or a turbo pulse has no button behind it any more and
    /// reads full.
    pub fn held_by(&self) -> HashMap<String, Vec<(Btn, usize)>> {
        let mut out: HashMap<String, Vec<(Btn, usize)>> = HashMap::new();
        for p in self.presses.iter().filter(|p| !p.ended) {
            for pin in &p.held {
                out.entry(pin.clone())
                    .or_default()
                    .push((p.owner, p.binding));
            }
        }
        out
    }

    /// The runtime for a layer switched to while `held` were down (`chords`
    /// being the old runtime's stack, oldest first).
    ///
    /// JSM keeps a press's mapping until the button lets go, so a press that
    /// switched layers — `L3 = PS_L3' "L3.txt"\` — still taps PS_L3 on release:
    /// the old layer's runtime finishes it (`retire`). This one must not see
    /// those buttons go down as fresh presses of its own, so they start here as
    /// already down; letting go of one is nothing, and the next press is this
    /// layer's. The ones this layer holds as chords stack as chords, so a held
    /// layer button can still shift the layer it switched to.
    pub fn continuing(cfg: &Compiled, held: &[Btn], chords: &[Btn]) -> Runtime {
        let mut rt = Runtime::default();
        for &b in held {
            rt.buttons.entry(b).or_default().down = true;
        }
        let order = chords.iter().chain(held.iter()).copied();
        for b in order {
            if held.contains(&b) && is_chord_button(cfg, b) && !rt.chords.contains(&b) {
                rt.chords.push(b);
            }
        }
        rt
    }

    /// The buttons down right now.
    pub fn held_buttons(&self) -> Vec<Btn> {
        let mut v: Vec<Btn> = self
            .buttons
            .iter()
            .filter(|(_, r)| r.down)
            .map(|(b, _)| *b)
            .collect();
        v.sort_by_key(|b| b.name());
        v
    }

    /// This layer has been switched away from: it only finishes the presses
    /// already under way (their releases, taps and holds) and lets its timed
    /// pins run out. A toggle it left on goes off now, as it did when a switch
    /// threw the whole runtime away.
    pub fn retire(&mut self) {
        self.toggles.clear();
    }

    /// Nothing left for a retired layer to do: no press under way, no tap
    /// waiting on a double press or running out its time, no pair waiting.
    pub fn finished(&self) -> bool {
        self.presses.iter().all(|p| p.ended)
            && self.timed.is_empty()
            && self.toggles.is_empty()
            && self.buttons.values().all(|r| {
                r.pending_tap.is_none() && !matches!(r.role, Role::WaitSim { .. } | Role::WaitChord)
            })
    }

    /// Start the clock this far in, for a test of a long session without
    /// ticking through it.
    #[cfg(test)]
    pub(crate) fn wind_clock(&mut self, secs: Secs) {
        self.t = secs;
    }

    /// Advance one tick. `down` answers "is this JSM button pressed right now?".
    ///
    /// `chord_only` names buttons that may stack a chord but must not run a
    /// binding of their own — a trigger in `X_LT` mode, whose pull goes straight
    /// to the virtual pad. JSM keeps the same split: that trigger returns early
    /// out of its state machine and pokes the chord stack by hand.
    pub fn tick(
        &mut self,
        cfg: &Compiled,
        timings: &Timings,
        dt: f32,
        down: &dyn Fn(Btn) -> bool,
        chord_only: &dyn Fn(Btn) -> bool,
    ) -> &Outputs {
        self.t += dt as Secs;
        self.out = Outputs::default();
        self.timed.retain(|t| t.until > self.t);

        // Buttons the config cares about, in a stable order so a tie between two
        // buttons pressed in the same tick resolves the same way every time.
        let mut watched: Vec<Btn> = cfg.mentioned.iter().copied().collect();
        watched.sort_by_key(|b| b.name());

        // A chord-only button never reaches the press machinery, so it is stacked
        // and unstacked here and left out of everything below. Any binding it has
        // stays silent, which is what JSM does and what the editor promises on the
        // line.
        watched.retain(|&b| {
            if !chord_only(b) {
                return true;
            }
            let held = down(b);
            if held && !self.chords.contains(&b) {
                if is_chord_button(cfg, b) {
                    self.chords.push(b);
                }
            } else if !held {
                self.chords.retain(|&c| c != b);
            }
            self.buttons.entry(b).or_default().down = held;
            false
        });

        // ── releases first, so a button freed this tick can't also start a pair
        for &b in &watched {
            let now = down(b);
            let was = self.buttons.entry(b).or_default().down;
            if was && !now {
                self.release(b, cfg, timings);
            }
        }
        // ── then presses
        for &b in &watched {
            let now = down(b);
            let was = self.buttons.entry(b).or_default().down;
            if !was && now {
                self.press(b, cfg, timings);
            }
            let run = self.buttons.entry(b).or_default();
            run.down = now;
        }
        // ── a simultaneous press that ran out of patience resolves on its own
        for &b in &watched {
            let expired =
                matches!(self.buttons[&b].role, Role::WaitSim { until } if until <= self.t);
            if expired {
                self.settle(b, cfg, timings);
            }
        }
        // ── a press held back for a chord: done once the chord has come or its
        // wait is over. After the presses, so a chord button that went down this
        // tick counts.
        for &b in &watched {
            if matches!(self.buttons[&b].role, Role::WaitChord) {
                self.settle(b, cfg, timings);
            }
        }
        // ── a tap held back for a double press that never came
        for &b in &watched {
            let due = match self.buttons[&b].pending_tap {
                Some((binding, at)) if at <= self.t => Some(binding),
                _ => None,
            };
            if let Some(binding) = due {
                self.buttons.entry(b).or_default().pending_tap = None;
                self.fire(binding, EventMod::Tap, cfg, None);
            }
        }

        self.advance_presses(cfg, timings);
        self.compose();
        &self.out
    }

    // ── press lifecycle ──────────────────────────────────────────────────────

    fn press(&mut self, b: Btn, cfg: &Compiled, timings: &Timings) {
        {
            let run = self.buttons.entry(b).or_default();
            run.down = true;
            run.since = self.t;
        }
        if is_chord_button(cfg, b) && !self.chords.contains(&b) {
            self.chords.push(b);
        }

        // A second press inside the window turns into the double-press binding.
        let repeat = self.buttons[&b]
            .double_until
            .is_some_and(|until| self.t <= until);
        self.buttons.entry(b).or_default().double_until = None;
        if repeat {
            if let Some(i) = find(cfg, |t| matches!(t, Trigger::Double(x) if *x == b)) {
                self.buttons.entry(b).or_default().pending_tap = None;
                self.start(i, b, Vec::new(), self.t, cfg, timings);
                return;
            }
        }

        // A simultaneous pair needs both buttons inside the window: if any of
        // this button's partners is already waiting, they pair up now; if the
        // button has a pair at all, wait for it. (A button in two pairs waits
        // on both, and pairs with whichever arrives — JSM scans its partners
        // the same way.)
        let ready = cfg.bindings.iter().enumerate().find_map(|(i, x)| {
            let Trigger::Sim(a, c) = &x.trigger else {
                return None;
            };
            let p = if *a == b {
                *c
            } else if *c == b {
                *a
            } else {
                return None;
            };
            matches!(
                self.buttons.get(&p).map(|r| r.role),
                Some(Role::WaitSim { .. })
            )
            .then_some((i, p))
        });
        if let Some((i, partner)) = ready {
            self.take_over(partner);
            self.start(i, b, vec![partner], self.t, cfg, timings);
            return;
        }
        if cfg
            .bindings
            .iter()
            .any(|x| matches!(&x.trigger, Trigger::Sim(a, c) if *a == b || *c == b))
        {
            self.buttons.entry(b).or_default().role = Role::WaitSim {
                until: self.t + Secs::from(timings.sim),
            };
            return;
        }
        self.settle(b, cfg, timings);
    }

    /// Pick the binding for a button that is down and not waiting on a partner —
    /// unless a chord line's `~` says to hold it back a little longer, in which
    /// case it waits (`Role::WaitChord`) and is asked again next tick. With no
    /// `~` anywhere this is [`Self::resolve`], straight away: JSM's own timing.
    fn settle(&mut self, b: Btn, cfg: &Compiled, timings: &Timings) {
        let since = self.buttons[&b].since;
        let waited = self.t - since;
        if waited < own_wait(cfg, b) || self.chord_could_still_win(b, cfg, waited) {
            self.buttons.entry(b).or_default().role = Role::WaitChord;
            return;
        }
        // Held back for a simultaneous partner or a chord, the press still
        // starts where the button went down, so its hold time and tap are
        // measured as if it hadn't waited. JSM's does the same: its press time
        // is set as the button goes down, and the sim wait leaves it alone.
        self.resolve_at(b, since, cfg, timings, true);
    }

    /// Is a chord line `~`-waiting for a chord button that isn't down yet, and
    /// would win the press if it came now? (`ZR,E~40`: E pressed alone waits up
    /// to 40 ms for ZR.) A chord arriving now would be the newest, so it beats
    /// what's held at an equal rank and loses only to a better-ranked one.
    fn chord_could_still_win(&self, b: Btn, cfg: &Compiled, waited: Secs) -> bool {
        let now = self
            .best_chord(b, cfg)
            .map(|(i, _)| standing(cfg.bindings[i].rank));
        cfg.bindings.iter().any(|x| {
            let Trigger::Chord { chords, btn } = &x.trigger else {
                return false;
            };
            let Some(w) = x.btn_wait else { return false };
            *btn == b
                && chords.iter().any(|c| *c != b && !self.chords.contains(c))
                && waited < Secs::from(w)
                && now.is_none_or(|s| standing(x.rank) >= s)
        })
    }

    /// The chord binding `b` takes from what's held right now, and its chords:
    /// the best-standing one, and of those the chord pressed last — JSM's rule,
    /// the top of the stack, when nothing is ranked. Every chord of a binding
    /// has to be held for it to count at all.
    fn best_chord(&self, b: Btn, cfg: &Compiled) -> Option<(usize, Vec<Btn>)> {
        let mut best: Option<(usize, Vec<Btn>, u64, usize)> = None;
        for (i, x) in cfg.bindings.iter().enumerate() {
            let Trigger::Chord { chords, btn } = &x.trigger else {
                continue;
            };
            if *btn != b || !chords.iter().all(|c| self.chords.contains(c)) {
                continue;
            }
            let s = standing(x.rank);
            // Where the newest of its chords sits in the stack: the press order
            // JSM ranks by, and a multi-chord arrived with its last button.
            let newest = chords
                .iter()
                .map(|c| self.chords.iter().position(|h| h == c).unwrap_or(0))
                .max()
                .unwrap_or(0);
            if best
                .as_ref()
                .is_none_or(|&(_, _, bs, bn)| s > bs || (s == bs && newest > bn))
            {
                best = Some((i, chords.clone(), s, newest));
            }
        }
        best.map(|(i, chords, _, _)| (i, chords))
    }

    /// The diagonal `b` completes as it goes down: every one of its buttons is
    /// down, and `b` is one of them. Of the diagonals that qualify the longest
    /// wins, and of those the one whose members came down most recently. JSM
    /// leaves several diagonals at once to "undetermined behaviour"; a rule that
    /// always picks the same binding for the same press beats a coin flip, and
    /// the longest is the one the hand is clearly reaching for.
    fn best_diag(&self, b: Btn, cfg: &Compiled) -> Option<(usize, Vec<Btn>)> {
        let mut best: Option<(usize, Vec<Btn>, usize, Secs)> = None;
        for (i, x) in cfg.bindings.iter().enumerate() {
            let Trigger::Diag(m) = &x.trigger else {
                continue;
            };
            if !m.contains(&b) {
                continue;
            }
            let others: Vec<Btn> = m.iter().copied().filter(|m| *m != b).collect();
            // Down is enough: JSM matches a partner by "not NoPress", so a
            // button bound to nothing is a partner like any other.
            if others
                .iter()
                .any(|m| !self.buttons.get(m).is_some_and(|r| r.down))
            {
                continue;
            }
            let newest = others
                .iter()
                .map(|m| self.buttons[m].since)
                .fold(Secs::MIN, Secs::max);
            if best
                .as_ref()
                .is_none_or(|&(_, _, bs, bn)| m.len() > bs || (m.len() == bs && newest >= bn))
            {
                best = Some((i, others, m.len(), newest));
            }
        }
        best.map(|(i, others, _, _)| (i, others))
    }

    /// Hand back the binding of a button a press has just released. No diagonal
    /// is completed here: JSM swaps the released button's state into its partner,
    /// which lands in its plain press, and a diagonal is activated only by a
    /// button coming down. A handback that reached for diagonals would let
    /// overlapping ones pull each other's members away for ever.
    fn hand_back(&mut self, b: Btn, cfg: &Compiled, timings: &Timings) {
        self.resolve_at(b, self.t, cfg, timings, false);
    }

    /// Pick the binding for a button that is down and not waiting on a partner,
    /// the press starting at `at` rather than now. `fresh` says the button has
    /// just gone down, and so may complete a diagonal; a handback may not.
    fn resolve_at(&mut self, b: Btn, at: Secs, cfg: &Compiled, timings: &Timings, fresh: bool) {
        // A diagonal is complete the moment its last button comes down, and that
        // press takes the binding: the others release what they were doing and
        // ride along. No window, and no particular order — JSM's own rule, read
        // off its state machine, where the second button of the pair activates
        // the binding whichever of the two it is.
        if fresh {
            if let Some((i, members)) = self.best_diag(b, cfg) {
                let mut freed: Vec<Btn> = Vec::new();
                for &m in &members {
                    self.take_over(m);
                    freed.extend(self.break_group(m));
                }
                self.start(i, b, members, at, cfg, timings);
                // The buttons a broken group hands back take their own bindings
                // now.
                for q in freed {
                    let back = self
                        .buttons
                        .get(&q)
                        .is_some_and(|r| r.down && matches!(r.role, Role::Idle));
                    if back {
                        self.hand_back(q, cfg, timings);
                    }
                }
                return;
            }
        }
        // The best held chord wins, then the button's own binding.
        if let Some((i, chords)) = self.best_chord(b, cfg) {
            // `ZR~40,E`: ZR's own binding was waiting to see whether it would be
            // used as a chord, and E has come in time — so it never fires.
            let pressed = self.buttons.get(&b).map_or(self.t, |r| r.since);
            for (k, &c) in chords.iter().enumerate() {
                let Some(w) = cfg.bindings[i].chord_waits.get(k).copied().flatten() else {
                    continue;
                };
                if let Some(run) = self.buttons.get_mut(&c) {
                    if matches!(run.role, Role::WaitChord) && pressed < run.since + Secs::from(w) {
                        run.role = Role::Spent;
                    }
                }
            }
            self.start(i, b, Vec::new(), at, cfg, timings);
            return;
        }
        if let Some(i) = find(cfg, |t| matches!(t, Trigger::Simple(x) if *x == b)) {
            self.start(i, b, Vec::new(), at, cfg, timings);
            return;
        }
        self.buttons.entry(b).or_default().role = Role::Idle;
    }

    fn start(
        &mut self,
        binding: usize,
        owner: Btn,
        members: Vec<Btn>,
        at: Secs,
        cfg: &Compiled,
        timings: &Timings,
    ) {
        let idx = self.presses.len();
        self.presses.push(Press {
            binding,
            owner,
            members,
            start: at,
            hold_fired: false,
            turbo_next: at + Secs::from(timings.hold),
            held: Vec::new(),
            ended: false,
        });
        self.buttons.entry(owner).or_default().role = Role::Active(idx);
        for p in self.presses[idx].members.clone() {
            self.buttons.entry(p).or_default().role = Role::Follower(idx);
        }
        self.fire(binding, EventMod::Start, cfg, Some(idx));
    }

    /// End whatever press a button owns without firing its tap — used when a
    /// pair press takes the button over.
    fn take_over(&mut self, b: Btn) {
        if let Some(Role::Active(i)) = self.buttons.get(&b).map(|r| r.role) {
            self.end_press(i);
        }
        self.buttons.entry(b).or_default().pending_tap = None;
    }

    /// Break the diagonal press `b` is riding on, because a new press is taking
    /// `b`. Its keys go up, and the buttons left standing idle until their own
    /// bindings are handed back — JSM's swap of master and slave, for a group of
    /// any size. Returns the buttons freed.
    fn break_group(&mut self, b: Btn) -> Vec<Btn> {
        let Some(Role::Follower(j)) = self.buttons.get(&b).map(|r| r.role) else {
            return Vec::new();
        };
        let Some(p) = self.presses.get(j) else {
            return Vec::new();
        };
        if p.ended {
            return Vec::new();
        }
        let group: Vec<Btn> = std::iter::once(p.owner)
            .chain(p.members.iter().copied())
            .filter(|x| *x != b)
            .collect();
        self.end_press(j);
        for q in &group {
            self.buttons.entry(*q).or_default().role = Role::Idle;
        }
        group
    }

    fn release(&mut self, b: Btn, cfg: &Compiled, timings: &Timings) {
        self.chords.retain(|&c| c != b);
        let role = self.buttons.entry(b).or_default().role;
        self.buttons.entry(b).or_default().role = Role::Idle;
        self.buttons.entry(b).or_default().down = false;
        let (idx, group) = match role {
            Role::Active(i) => (
                i,
                self.presses
                    .get(i)
                    .map(|p| p.members.clone())
                    .unwrap_or_default(),
            ),
            Role::Follower(i) => (
                i,
                self.presses
                    .get(i)
                    .map(|p| {
                        std::iter::once(p.owner)
                            .chain(p.members.iter().copied())
                            .filter(|m| *m != b)
                            .collect()
                    })
                    .unwrap_or_default(),
            ),
            // Released while still waiting, for a simultaneous partner or for a
            // chord: its binding never started, so it starts now — as what it
            // would have been with the chords held now — and is over already.
            // Its keys go down and straight back up within this tick, before
            // anything reads them, so they're handed on as a tap's pulse: else a
            // quick press of `L = SHIFT` beside `L+R = Q` never reached the game.
            // (JSM moves the button to a press and lets it go on its next poll,
            // so its key is down for one poll; here it would be down for none.)
            Role::WaitSim { .. } | Role::WaitChord => {
                let since = self.buttons[&b].since;
                self.resolve_at(b, since, cfg, timings, true);
                let Some(Role::Active(i)) = self.buttons.get(&b).map(|r| r.role) else {
                    return;
                };
                self.buttons.entry(b).or_default().role = Role::Idle;
                let held = self
                    .presses
                    .get(i)
                    .map(|p| p.held.clone())
                    .unwrap_or_default();
                self.finish_press(i, b, cfg, timings);
                for pin in held {
                    self.timed.push(Timed {
                        pin,
                        until: self.t + TAP_HOLD,
                    });
                }
                return;
            }
            // Used as a chord, its own binding never started: nothing to end.
            Role::Spent | Role::Idle => return,
        };
        self.finish_press(idx, b, cfg, timings);
        // Releasing one button of a diagonal hands the others their own bindings
        // back, the way JSM's swaps master and slave.
        let was_diag = self.presses.get(idx).is_some_and(|p| {
            matches!(
                cfg.bindings.get(p.binding).map(|b| &b.trigger),
                Some(Trigger::Diag(_))
            )
        });
        for m in &group {
            self.buttons.entry(*m).or_default().role = Role::Idle;
        }
        if was_diag {
            for &m in &group {
                if self.buttons.get(&m).is_some_and(|r| r.down) {
                    self.hand_back(m, cfg, timings);
                }
            }
        }
    }

    /// Fire a press's release (and tap, when it was short) and drop its holds.
    fn finish_press(&mut self, idx: usize, b: Btn, cfg: &Compiled, timings: &Timings) {
        let Some(press) = self.presses.get(idx) else {
            return;
        };
        if press.ended {
            return;
        }
        let (binding, held_long, start) = (press.binding, press.hold_fired, press.start);
        self.fire(binding, EventMod::Release, cfg, None);
        // A press can lead to a double press when the button has one — but not
        // the double press itself: after one, the next press starts afresh.
        let leads_to_double = find(cfg, |t| matches!(t, Trigger::Double(x) if *x == b)).is_some()
            && !matches!(
                cfg.bindings.get(binding).map(|x| &x.trigger),
                Some(Trigger::Double(_))
            );
        let window = Secs::from(timings.double);
        if !held_long && self.t - start < Secs::from(timings.hold) {
            // A tap waits out the double-press window, counted from now, so
            // the two don't both fire.
            if leads_to_double {
                let run = self.buttons.entry(b).or_default();
                run.pending_tap = Some((binding, self.t + window));
                run.double_until = Some(self.t + window);
            } else {
                self.fire(binding, EventMod::Tap, cfg, None);
            }
        } else if leads_to_double {
            // Held past the hold time: counted from where the press began.
            self.buttons.entry(b).or_default().double_until = Some(start + window);
        }
        self.end_press(idx);
    }

    /// Release everything a press holds and mark it done.
    fn end_press(&mut self, idx: usize) {
        let Some(press) = self.presses.get_mut(idx) else {
            return;
        };
        if press.ended {
            return;
        }
        press.ended = true;
        let held = std::mem::take(&mut press.held);
        for pin in held {
            if let Some(n) = self.held.get_mut(&pin) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    self.held.remove(&pin);
                }
            }
        }
    }

    fn advance_presses(&mut self, cfg: &Compiled, timings: &Timings) {
        let live: Vec<usize> = self
            .presses
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.ended)
            .map(|(i, _)| i)
            .collect();
        for i in live {
            let (binding, start, hold_fired, turbo_next) = {
                let p = &self.presses[i];
                (p.binding, p.start, p.hold_fired, p.turbo_next)
            };
            if !hold_fired && self.t - start >= Secs::from(timings.hold) {
                self.presses[i].hold_fired = true;
                self.fire(binding, EventMod::Hold, cfg, Some(i));
            }
            // Turbo pulses only once the button has been held: `turbo_next`
            // starts one hold time in, then moves on by a turbo period each time.
            if self.t >= turbo_next {
                self.presses[i].turbo_next = self.t + Secs::from(timings.turbo);
                self.fire(binding, EventMod::Turbo, cfg, None);
            }
        }
        // Drop finished presses once nothing points at them any more.
        if self.presses.iter().all(|p| p.ended) && !self.presses.is_empty() {
            let owners: Vec<Btn> = self
                .buttons
                .iter()
                .filter(|(_, r)| matches!(r.role, Role::Active(_) | Role::Follower(_)))
                .map(|(b, _)| *b)
                .collect();
            if owners.is_empty() {
                self.presses.clear();
            }
        }
    }

    // ── firing one event of a binding ────────────────────────────────────────

    fn fire(&mut self, binding: usize, event: EventMod, cfg: &Compiled, press: Option<usize>) {
        let Some(b) = cfg.bindings.get(binding) else {
            return;
        };
        for step in b.steps.iter().filter(|s| s.event == event) {
            self.act(step.action, &step.out, event, press, b);
        }
    }

    fn act(
        &mut self,
        action: ActionMod,
        out: &Out,
        event: EventMod,
        press: Option<usize>,
        binding: &Binding,
    ) {
        let _ = binding;
        match out {
            // `Out::Midi` never gets here: compiling settles each one into the
            // `Out::Pin` it plays (`parse::settle_midi`).
            Out::None | Out::Unsupported { .. } | Out::Midi(_) => {}
            // Held, tapped and toggled exactly as a key is, under its reserved
            // pin — see `GyroAction::pin`. Asserted only on the tick it fired, a
            // `GYRO_OFF` binding switched the gyro off for one tick.
            Out::Gyro(g) => self.hold_pin(action, &g.pin(), event, press, true),
            Out::Calibrate => {}
            // A turn is started, not held: it runs its time out on its own.
            Out::Flick { deg, secs } => self.out.flicks.push((*deg, *secs)),
            Out::Command(c) => self.out.commands.push(c.clone()),
            Out::Set { name, value } => self.out.settings.push((name.clone(), value.clone())),
            // Both are acted on by `eval.rs`, which owns the tab the module runs
            // and the state a reset throws away.
            Out::Layer(tab) => self.out.layer = Some(tab.clone()),
            Out::Reset => self.out.reset = true,
            Out::Rumble { strong, weak } => self.out.rumble = Some((*strong, *weak)),
            Out::Pulse(pin) => self.timed.push(Timed {
                pin: pin.clone(),
                until: self.t + TAP_HOLD,
            }),
            Out::Pin(pin) | Out::Bend { pin, .. } => {
                self.hold_pin(action, pin, event, press, false)
            }
        }
    }

    /// Drive `pin` the way `action` and `event` say. `long_tap` is JSM's rule for
    /// gyro actions and calibration: a tap of one lasts much longer than a key's.
    fn hold_pin(
        &mut self,
        action: ActionMod,
        pin: &String,
        event: EventMod,
        press: Option<usize>,
        long_tap: bool,
    ) {
        match action {
            ActionMod::Toggle => {
                if !self.toggles.remove(pin) {
                    self.toggles.insert(pin.clone());
                }
            }
            ActionMod::Instant => {
                self.timed.push(Timed {
                    pin: pin.clone(),
                    until: self.t + INSTANT_HOLD,
                });
            }
            ActionMod::Release => {
                self.toggles.remove(pin);
                self.held.remove(pin);
                self.timed.retain(|t| &t.pin != pin);
            }
            ActionMod::None => match event {
                // Held until the button lets go.
                EventMod::Start | EventMod::Hold => {
                    *self.held.entry(pin.clone()).or_insert(0) += 1;
                    if let Some(i) = press {
                        if let Some(p) = self.presses.get_mut(i) {
                            p.held.push(pin.clone());
                        }
                    }
                }
                // A tap is a short press of its own (see `long_tap`).
                EventMod::Tap | EventMod::Turbo => {
                    let hold = if long_tap {
                        EXTENDED_TAP_HOLD
                    } else {
                        TAP_HOLD
                    };
                    self.timed.push(Timed {
                        pin: pin.clone(),
                        until: self.t + hold,
                    });
                }
                EventMod::Release => {}
            },
        }
    }

    fn compose(&mut self) {
        let held = self
            .held
            .keys()
            .chain(self.timed.iter().map(|t| &t.pin))
            .chain(self.toggles.iter());
        for pin in held {
            // A gyro action's reserved pin comes out as the action, never as a pin.
            match GyroAction::from_pin(pin) {
                Some(g) => {
                    self.out.gyro.insert(g);
                }
                None => {
                    self.out.pins.insert(pin.clone());
                }
            }
        }
    }
}

// ── lookups over the compiled config ────────────────────────────────────────

fn find(cfg: &Compiled, pred: impl Fn(&Trigger) -> bool) -> Option<usize> {
    cfg.bindings.iter().position(|b| pred(&b.trigger))
}

/// How long a chord button's own binding waits to see whether it gets used as a
/// chord: the longest `~` on its side of any chord line (`ZR~40,E`, `A~40*B,E`),
/// 0 for none.
fn own_wait(cfg: &Compiled, b: Btn) -> Secs {
    cfg.bindings
        .iter()
        .filter_map(|x| match &x.trigger {
            Trigger::Chord { chords, .. } => chords
                .iter()
                .position(|c| *c == b)
                .and_then(|k| x.chord_waits.get(k).copied().flatten()),
            _ => None,
        })
        .fold(0.0, |a, w| a.max(Secs::from(w)))
}

/// A button that other bindings — or settings — hang off while it is held.
fn is_chord_button(cfg: &Compiled, b: Btn) -> bool {
    cfg.bindings
        .iter()
        .any(|x| matches!(&x.trigger, Trigger::Chord { chords, .. } if chords.contains(&b)))
        || cfg.modeshifts.iter().any(|m| m.chord == b)
}
