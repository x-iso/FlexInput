//! Material grouping + per-model default colour schemes for the 3D controller
//! viewer. Each mesh part (named by its `.obj` file, e.g. `top_shell`,
//! `bottom_shell`, `extra`, `left_cap`, `left_ring`) maps to a [`MaterialGroup`];
//! the viewer node stores a per-group colour scheme (defaulting to a per-model
//! palette that approximates the real controller). The mic (when a model has
//! one) is a fixed non-editable colour.
//!
//! Two parts get special roles:
//! - `bottom_shell` is the controller's *secondary* shell piece
//!   ([`ShellSecondary`]). On the DualSense it is black by default; on every
//!   other model it defaults to matching the main shell, but keeps its own
//!   control.
//! - `extra` is the **LED strip** ([`Led`]) on the DualSense / DualShock 4.
//!   Its scheme colour is the fallback; the viewer relays the live device LED
//!   colour onto it when available.
//!
//! The four face buttons and the two sticks are each split so they can be
//! coloured independently (many pads have coloured ABXY, or contrasting
//! sticks). [`ROWS`] groups the fine-grained groups into labelled editor rows.

/// A recolourable (or, for `Mic`, fixed) material group. The discriminant is the
/// stable index into a `Scheme` array — do not reorder after shipping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum MaterialGroup {
    /// Main shell (`top_shell` + any unclassified shell piece).
    ShellMain = 0,
    /// Secondary shell (`bottom_shell`) — separate control, black on DualSense.
    ShellSecondary = 1,
    /// LED strip / lightbar (`extra`). Relays the live device LED when available.
    Led = 2,
    Touchpad = 3,
    /// Face buttons, individually recolourable (A/B/X/Y = south/east/west/north).
    FaceA = 4,
    FaceB = 5,
    FaceX = 6,
    FaceY = 7,
    Dpad = 8,
    Menu = 9,
    Bumper = 10,
    Trigger = 11,
    /// Left stick: dome + cap + rim.
    LeftDome = 12,
    LeftCap = 13,
    LeftRim = 14,
    /// Right stick: dome + cap + rim.
    RightDome = 15,
    RightCap = 16,
    RightRim = 17,
    /// PS / Xbox / Home logo button (`guide`).
    Logo = 18,
    /// Fixed cloudy-white; never user-editable.
    Mic = 19,
    /// Paddles, back buttons and rail buttons: `paddle1`–`paddle4`, a Joy-Con's
    /// SL/SR, and any rear `back` button the model names that way. Kept apart
    /// from Bumper so paddles on a pad whose bumpers are a highlight colour can
    /// be toned down (and vice versa).
    BackSide = 20,
}

/// Number of material groups (length of a [`Scheme`]).
pub const N_GROUPS: usize = 21;

/// Per-group RGBA colour scheme, indexed by `MaterialGroup as usize`. Alpha
/// 255 = opaque; anything lower renders the group as translucent plastic
/// (drawn in a sorted blend pass after the opaque parts).
pub type Scheme = [[u8; 4]; N_GROUPS];

/// How one group's plastic is finished and what is printed on it — the
/// counterpart of its colour, edited in the same place as its colour because a
/// material is one thing: what it looks like AND how it is lit. The whole
/// model's shading (the key light, ambient) stays global — a pad is lit by one
/// lamp, not by twenty.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finish {
    /// How much highlight the group is allowed at all, 0..1. 0 is the flat
    /// shading; matte plastic sits low, a polished or wet shell high.
    pub gloss: f32,
    /// How tight that highlight is, 0..1 — its width rather than its
    /// brightness, and it only reads once `gloss` is up. Low is rubberised
    /// grip plastic; high is a small hard glint on polished plastic.
    pub polish: f32,
    /// How much of the group's artwork reaches its colour, 0..1. 0 turns the
    /// detail pass off for the group: nothing is read, cut or uploaded for it.
    pub art: f32,
    /// Print the pad family's own marks (the letters, arrows and shapes a real
    /// pad has on it) on this group's parts, where a part carries them and no
    /// file artwork covers the part first.
    pub marks: bool,
    /// The ink a printed mark is laid down in: rgb in 0..1, with `.3` as the flag.
    /// 0 means take the tone from the part (light ink on dark plastic, dark ink on
    /// light), which is how a real pad's printing reads either way round; 1 means
    /// print exactly this colour, for the pad whose legends are a colour of their
    /// own. The mark is still a SHAPE in the print pass — this only says what ink
    /// it is made of, never what picture it carries.
    pub mark_col: [f32; 4],
}

/// Every group's finish, indexed like a [`Scheme`].
pub type Finishes = [Finish; N_GROUPS];

impl Finish {
    /// The finish every group had before there were per-group settings: the
    /// flat shading this viewer shipped with, artwork off. A model-wide base
    /// is written into every group that carries no override of its own, so a
    /// patch that never touches a swatch's popup draws exactly as it did.
    pub const BASE: Finish =
        Finish { gloss: 0.0, polish: 0.45, art: 0.0, marks: true, mark_col: [0.0; 4] };

    /// Every group at the base: what a `ControllerLive` starts from.
    pub const ALL_BASE: Finishes = [Finish::BASE; N_GROUPS];

    /// Is this finish the base in every field — i.e. does storing it add
    /// nothing over the model's base values?
    pub fn is_base(&self) -> bool {
        self == &Finish::BASE
    }
}

/// The suffix a group's finish rides under in a `.fxcol` map, beside its colour:
/// `"shell@finish"`. A material is one thing, so its two halves are written side
/// by side - which is also what lets a model's own palette (`colors.fxcol`) and a
/// user's preset (`presets/*.fxcol`) carry the same shape.
pub const FINISH_SUFFIX: &str = "@finish";

/// The map key a group's finish lives under: its colour's key plus
/// [`FINISH_SUFFIX`].
pub fn finish_key(g: MaterialGroup) -> String {
    format!("{}{}", g.key(), FINISH_SUFFIX)
}

/// One `"<group>@finish"` entry read: `[gloss, polish, art, marks]`, with the
/// print's ink trailing when the print has an ink of its own. A component the
/// entry leaves out takes `base`, so a partially written entry still reads and a
/// file written before the print had an ink keeps the meaning it had then.
pub fn finish_from_arr(arr: &[serde_json::Value], base: Finish) -> Finish {
    let num = |i: usize, d: f32| {
        arr.get(i)
            .and_then(|v| v.as_f64())
            .map(|v| v as f32)
            .unwrap_or(d)
    };
    Finish {
        gloss: num(0, base.gloss),
        polish: num(1, base.polish),
        art: num(2, base.art),
        marks: arr
            .get(3)
            .and_then(|v| v.as_bool().or_else(|| v.as_f64().map(|v| v != 0.0)))
            .unwrap_or(base.marks),
        mark_col: [
            num(4, base.mark_col[0]),
            num(5, base.mark_col[1]),
            num(6, base.mark_col[2]),
            num(7, base.mark_col[3]),
        ],
    }
}

/// Fixed colour for the mic capsule — a soft cloudy white.
pub const MIC_COLOR: [u8; 3] = [224, 223, 216];

/// Default "white" for light-shelled controllers. Pure white reads as too
/// bright / unrealistic under the flat shading, so we use a soft grey-white.
pub const SOFT_WHITE: [u8; 3] = [175, 175, 175];

/// Filename of the per-model editable default palette inside each model folder.
pub const DEFAULT_SCHEME_FILE: &str = "colors.fxcol";

/// Editor rows: a display label + the material swatches shown on that row.
pub const ROWS: &[(&str, &[MaterialGroup])] = &[
    ("Shell", &[MaterialGroup::ShellMain, MaterialGroup::ShellSecondary]),
    ("LED", &[MaterialGroup::Led]),
    ("Touchpad", &[MaterialGroup::Touchpad]),
    (
        "Buttons",
        &[
            MaterialGroup::FaceA,
            MaterialGroup::FaceB,
            MaterialGroup::FaceX,
            MaterialGroup::FaceY,
            MaterialGroup::Dpad,
            MaterialGroup::Menu,
            MaterialGroup::Logo,
        ],
    ),
    ("Shoulders", &[MaterialGroup::Bumper, MaterialGroup::Trigger]),
    ("Back/Side", &[MaterialGroup::BackSide]),
    (
        "Left stick",
        &[MaterialGroup::LeftDome, MaterialGroup::LeftCap, MaterialGroup::LeftRim],
    ),
    (
        "Right stick",
        &[MaterialGroup::RightDome, MaterialGroup::RightCap, MaterialGroup::RightRim],
    ),
];

impl MaterialGroup {
    /// Short per-swatch label (tooltip in the editor).
    pub fn label(self) -> &'static str {
        match self {
            MaterialGroup::ShellMain => "Shell — main",
            MaterialGroup::ShellSecondary => "Shell — secondary (bottom)",
            MaterialGroup::Led => "LED strip (relays live device LED)",
            MaterialGroup::Touchpad => "Touchpad",
            MaterialGroup::FaceA => "Face A / Cross (south)",
            MaterialGroup::FaceB => "Face B / Circle (east)",
            MaterialGroup::FaceX => "Face X / Square (west)",
            MaterialGroup::FaceY => "Face Y / Triangle (north)",
            MaterialGroup::Dpad => "D-pad",
            MaterialGroup::Menu => "Menu buttons",
            MaterialGroup::Bumper => "Bumpers",
            MaterialGroup::Trigger => "Triggers",
            MaterialGroup::LeftDome => "Left stick dome",
            MaterialGroup::LeftCap => "Left stick cap",
            MaterialGroup::LeftRim => "Left stick rim",
            MaterialGroup::RightDome => "Right stick dome",
            MaterialGroup::RightCap => "Right stick cap",
            MaterialGroup::RightRim => "Right stick rim",
            MaterialGroup::Logo => "Logo",
            MaterialGroup::Mic => "Mic",
            MaterialGroup::BackSide => "Back / side buttons (paddles, SL/SR)",
        }
    }

    /// Every group, in the order their discriminants run (= a [`Scheme`]'s
    /// indices). The enum is `repr(usize)` and contiguous, so an index-to-group
    /// lookup is a table and not a cast.
    pub const ALL: [MaterialGroup; N_GROUPS] = [
        MaterialGroup::ShellMain,
        MaterialGroup::ShellSecondary,
        MaterialGroup::Led,
        MaterialGroup::Touchpad,
        MaterialGroup::FaceA,
        MaterialGroup::FaceB,
        MaterialGroup::FaceX,
        MaterialGroup::FaceY,
        MaterialGroup::Dpad,
        MaterialGroup::Menu,
        MaterialGroup::Bumper,
        MaterialGroup::Trigger,
        MaterialGroup::LeftDome,
        MaterialGroup::LeftCap,
        MaterialGroup::LeftRim,
        MaterialGroup::RightDome,
        MaterialGroup::RightCap,
        MaterialGroup::RightRim,
        MaterialGroup::Logo,
        MaterialGroup::Mic,
        MaterialGroup::BackSide,
    ];

    /// The group with the given scheme index.
    pub fn from_index(i: usize) -> Self {
        Self::ALL[i.min(N_GROUPS - 1)]
    }

    /// The groups that ARE inputs — everything an x-ray ghost can be drawn for.
    /// The shells, the LED strip and the mic are not inputs: they never light as
    /// a press (the LED relays the device's own lightbar, which is not a
    /// highlight the user's accent owns), so a colour for them would be a
    /// setting that can never do anything.
    pub const INPUT_GROUPS: &'static [MaterialGroup] = &[
        MaterialGroup::Touchpad,
        MaterialGroup::FaceA,
        MaterialGroup::FaceB,
        MaterialGroup::FaceX,
        MaterialGroup::FaceY,
        MaterialGroup::Dpad,
        MaterialGroup::Menu,
        MaterialGroup::Logo,
        MaterialGroup::Bumper,
        MaterialGroup::Trigger,
        MaterialGroup::LeftDome,
        MaterialGroup::LeftCap,
        MaterialGroup::LeftRim,
        MaterialGroup::RightDome,
        MaterialGroup::RightCap,
        MaterialGroup::RightRim,
        MaterialGroup::BackSide,
    ];

    /// Stable param key for persisting a per-group override.
    pub fn key(self) -> &'static str {
        match self {
            MaterialGroup::ShellMain => "shell",
            MaterialGroup::ShellSecondary => "shell_secondary",
            MaterialGroup::Led => "led",
            MaterialGroup::Touchpad => "touchpad",
            MaterialGroup::FaceA => "face_a",
            MaterialGroup::FaceB => "face_b",
            MaterialGroup::FaceX => "face_x",
            MaterialGroup::FaceY => "face_y",
            MaterialGroup::Dpad => "dpad",
            MaterialGroup::Menu => "menu",
            MaterialGroup::Bumper => "bumper",
            MaterialGroup::Trigger => "trigger",
            MaterialGroup::LeftDome => "left_dome",
            MaterialGroup::LeftCap => "left_cap",
            MaterialGroup::LeftRim => "left_rim",
            MaterialGroup::RightDome => "right_dome",
            MaterialGroup::RightCap => "right_cap",
            MaterialGroup::RightRim => "right_rim",
            MaterialGroup::Logo => "logo",
            MaterialGroup::Mic => "mic",
            MaterialGroup::BackSide => "back_side",
        }
    }
}

/// The input icon this part is printed with, as the pin name the `gp:` icon
/// family is keyed by (`btn_south`, `dpad_up`, `btn_lb`, …), or `None` for a
/// part that carries no marking. The 3D viewer's glyph artwork comes from the
/// same SVGs the mapping cards and colour pills draw, so a button shows the
/// letter or shape that pad family really prints on it.
///
/// Deliberately keyed by MESH PART name rather than by material group: the four
/// D-pad arms are one group but four different arrows, and the two bumpers are
/// one group with an LB and an RB.
pub fn icon_pin_for_part(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    Some(match n.as_str() {
        "a_button" => "btn_south",
        "b_button" => "btn_east",
        "x_button" => "btn_west",
        "y_button" => "btn_north",
        // The Steam Controller names its faces by compass point and its
        // shoulders by what they are — the same four buttons and two paddles
        // every other model calls A/B/X/Y and LB/RB.
        "south_button" => "btn_south",
        "north_button" => "btn_north",
        "east_button" => "btn_east",
        "west_button" => "btn_west",
        "left_shoulder" => "btn_lb",
        "right_shoulder" => "btn_rb",
        "dpad_up" => "dpad_up",
        "dpad_down" => "dpad_down",
        "dpad_left" => "dpad_left",
        "dpad_right" => "dpad_right",
        // The one-piece D-pad some models carry, and its diagonal halves.
        "dpad" => "dpad",
        "left_bumper" => "btn_lb",
        "right_bumper" => "btn_rb",
        "left_trigger" => "left_trigger",
        "right_trigger" => "right_trigger",
        "start_button" => "btn_start",
        "back_button" => "btn_back",
        "guide_button" | "home_button" => "btn_guide",
        // The Switch Pro's capture button is named for its shape.
        "misc" | "misc1" => "btn_capture",
        // Back paddles and Joy-Con rails, which every family labels in text
        // (their `gp:` icons are the letters cut out of the paddle shape) and
        // which a real pad prints exactly that way. The numbering follows the
        // pins' own rows: 1/2 are the upper pair, 3/4 the lower.
        //
        // BOTH spellings, because a model's part names depend on which layout its
        // folder uses (`obj::SDL_PART_NAMES` renames a fork-layout model's parts
        // as it loads them): a Joy-Con half keeps SDL's `paddle1`/`paddle3` for
        // its SL/SR rail, counted by grip position, while the Steam Controller's
        // arrive as `paddle_l1`…`paddle_r2` in SDL's button order — where
        // `paddle1` is the RIGHT upper paddle, not the left one. Guessing the
        // order from the bare numbers puts a label on the wrong hand's paddle.
        "paddle1" => "btn_paddle_l1",
        "paddle2" => "btn_paddle_r1",
        "paddle3" => "btn_paddle_l2",
        "paddle4" => "btn_paddle_r2",
        "paddle_l1" => "btn_paddle_l1",
        "paddle_r1" => "btn_paddle_r1",
        "paddle_l2" => "btn_paddle_l2",
        "paddle_r2" => "btn_paddle_r2",
        // Sticks are deliberately absent: no pad family prints a mark on a
        // rubber stick cap. (The dome/cap/rim meshes' own unwraps would smear a
        // mark across their curved sides too, but the viewer projects printed
        // marks onto their own plane rather than trusting those — see
        // `texture::decal_uvs` — so this is a choice about pads, not a
        // limitation of the mesh.)
        _ => return None,
    })
}

/// The family's own mark for a pin, as the artwork key the viewer rasterizes: a
/// printed WORD where the family labels that control in type (see
/// [`mark_text`]), otherwise the `gp:` drawing for it. `None` where the family
/// has neither, which is how a part ends up bare — and `None` for a d-pad pin,
/// where there is a drawing but it is deliberately not printed (see
/// [`has_builtin_marks`]: a user's own `@mark` file is the only thing that
/// reaches those arms).
///
/// One place decides that order, so the offline render test draws the marks the
/// viewer really prints rather than a copy of the rules.
pub fn family_mark(model: &str, pin: &str) -> Option<String> {
    if is_dpad_pin(pin) {
        return None;
    }
    if let Some(word) = mark_text(model, pin) {
        return Some(format!("text:{word}"));
    }
    let skin = crate::canvas::remapper_icons::skin_for_model(model);
    crate::canvas::remapper_icons::gp_pin_svg(skin, pin).map(|_| format!("glyph:{pin}"))
}

/// The d-pad's own pins, which print nothing of theirs.
pub fn is_dpad_pin(pin: &str) -> bool {
    pin == "dpad" || pin.starts_with("dpad_")
}

/// Whether a group carries the family's printed marks unless the user says
/// otherwise — the default the material's window starts with, and one switch
/// away from being turned on. Two answers, and the reason for each:
///
/// - **D-pad: off.** No family's icon set draws d-pad arrows the way a real pad
///   moulds them — ours are pictograms of a whole cross or a chunky arrow, and
///   printed on one arm they read as a sticker rather than as the moulding.
/// - **Menu on a DualSense or a Joy-Con: off.** Those pads carry no legend on
///   the button at all — the DualSense prints the create/options ICON on the
///   shell above the button, a Joy-Con its +/− on the shell too — so a mark on
///   the button itself is a detail the real object does not have.
/// - **Shoulders and triggers: off.** A real pad moulds `L1` / `LB` into the
///   shoulder, but it is small, and the viewer draws its parts large and close:
///   the word came to read as a decal across the button rather than as its
///   printing. Off by default, and a size worth having when asked for.
///
/// The rear paddles and rails stay ON: those are the marks a pad's own naming
/// puts on them (`L4`, `SL`), which is what they are called by everywhere else
/// in the program.
pub fn prints_marks_by_default(model: &str, g: MaterialGroup) -> bool {
    use MaterialGroup::*;
    match g {
        Dpad => false,
        Bumper | Trigger => false,
        Menu => {
            let m = model.to_ascii_lowercase();
            !(m.contains("dualsense") || m.contains("joycon") || m.contains("joy_con"))
        }
        _ => true,
    }
}

/// Whether the pad family has a mark of its own to print on a group at all, with
/// no file loaded. One group has none: the d-pad. Its arms are moulded parts of
/// one cross and no family's icon set draws them the way the plastic is, so
/// switching its print on asks for a mark of the user's own
/// (`textures/<group>@mark…`) rather than getting our pictogram — and the
/// window says so when there is nothing loaded to print.
pub fn has_builtin_marks(g: MaterialGroup) -> bool {
    !matches!(g, MaterialGroup::Dpad)
}

/// How big a legend word is on a group's parts: `(width, height)`, each a share
/// of the part it sits on — the width over the part's longer span, the height
/// over its shorter one (see `texture::raster_text`, which takes the lesser of
/// the two). One number cannot answer both shapes.
///
/// A shoulder or trigger is a broad part carrying small moulded lettering, so the
/// height limit is what bites: a lone `L` is a narrow shape, and a generous
/// height limit lets it stand nearly as tall as the part and read as a decal
/// rather than as its label. A rear paddle or a Joy-Con rail is the other way
/// round — a narrow strip whose whole point is the word on it — so there the
/// height may run up the strip and the width does the bounding.
pub fn legend_size(g: MaterialGroup) -> (f32, f32) {
    use MaterialGroup::*;
    match g {
        Bumper | Trigger => (0.30, 0.35),
        BackSide => (0.42, 0.65),
        _ => (0.30, 0.35),
    }
}

/// The word a part is labelled with, for the controls every family names in
/// TYPE rather than in a drawing: shoulders, triggers and rear paddles. Their
/// `gp:` icons wind the word into the plate (an outline of a pill with an
/// outline of a word beside it), so there is no mark in them to recover — while
/// the real pad has those very letters moulded into the button. Setting the word
/// ourselves is what puts a label back where the icons cannot be read.
///
/// `None` for everything else: those carry a drawing (`A`, a cross, an arrow),
/// and [`crate::model::texture::glyph_svg_for_pin`] has them.
pub fn mark_text(model: &str, pin: &str) -> Option<&'static str> {
    use crate::canvas::remapper_icons::Skin;
    let word = match (crate::canvas::remapper_icons::skin_for_model(model), pin) {
        // Nintendo's rails are SL and SR on both halves; the paddles of a pad
        // with no rail are numbered, which is what its own app calls them.
        (Skin::SwitchPro, "btn_lb") => "L",
        (Skin::SwitchPro, "btn_rb") => "R",
        (Skin::SwitchPro, "left_trigger") => "ZL",
        (Skin::SwitchPro, "right_trigger") => "ZR",
        (Skin::SwitchPro, "btn_paddle_l1" | "btn_paddle_r1") => "SL",
        (Skin::SwitchPro, "btn_paddle_l2" | "btn_paddle_r2") => "SR",
        // The Steam Controller's back buttons are L4/L5 and R4/R5 — the names
        // its own reports use and its icon set draws.
        (Skin::Steam, "btn_lb") => "L",
        (Skin::Steam, "btn_rb") => "R",
        (Skin::Steam, "left_trigger") => "LT",
        (Skin::Steam, "right_trigger") => "RT",
        (Skin::Steam, "btn_paddle_l1") => "L4",
        (Skin::Steam, "btn_paddle_r1") => "R4",
        (Skin::Steam, "btn_paddle_l2") => "L5",
        (Skin::Steam, "btn_paddle_r2") => "R5",
        // PlayStation counts its shoulders and triggers from one.
        (Skin::Playstation, "btn_lb") => "L1",
        (Skin::Playstation, "btn_rb") => "R1",
        (Skin::Playstation, "left_trigger") => "L2",
        (Skin::Playstation, "right_trigger") => "R2",
        (Skin::Playstation, "btn_paddle_l1") => "P1",
        (Skin::Playstation, "btn_paddle_r1") => "P2",
        (Skin::Playstation, "btn_paddle_l2") => "P3",
        (Skin::Playstation, "btn_paddle_r2") => "P4",
        (Skin::Xbox, "btn_lb") => "LB",
        (Skin::Xbox, "btn_rb") => "RB",
        (Skin::Xbox, "left_trigger") => "LT",
        (Skin::Xbox, "right_trigger") => "RT",
        (Skin::Xbox, "btn_paddle_l1") => "P1",
        (Skin::Xbox, "btn_paddle_r1") => "P2",
        (Skin::Xbox, "btn_paddle_l2") => "P3",
        (Skin::Xbox, "btn_paddle_r2") => "P4",
        _ => return None,
    };
    Some(word)
}

/// Map a part's `.obj` name to its material group. Order matters — specific
/// names are matched before the generic shell fallback.
pub fn group_for_part(name: &str) -> MaterialGroup {
    use MaterialGroup::*;
    let n = name.to_ascii_lowercase();
    let right = n.starts_with("right");
    if n.contains("mic") {
        return Mic;
    }
    // Home/guide logo button, plus the Switch Pro capture (screenshot) button
    // — the model names that part "misc" — which shares the home button's
    // colour group per user preference.
    if n.contains("guide")
        || n.contains("capture")
        || n.contains("screenshot")
        || n.starts_with("misc")
    {
        return Logo;
    }
    // The `extra` mesh on DS/DS4 is the LED strip; also match explicit names.
    if n.contains("extra") || n.contains("led") || n.contains("light") {
        return Led;
    }
    if n.contains("touch") {
        return Touchpad; // touchpad, touch_point1/2
    }
    if n.starts_with("dpad") {
        return Dpad;
    }
    if n.ends_with("_cap") {
        return if right { RightCap } else { LeftCap };
    }
    if n.ends_with("_ring") {
        return if right { RightRim } else { LeftRim };
    }
    if n.ends_with("_stick") {
        return if right { RightDome } else { LeftDome };
    }
    // Paddles and rail buttons (a Joy-Con's SL/SR, a Steam Controller's or
    // Elite's rear paddles) get their own group: on a neon Joy-Con they came
    // out neon with the shell, and colouring them with the bumpers ties the
    // rear buttons to the shoulder buttons' colour for no reason.
    if n.contains("paddle") {
        return BackSide;
    }
    if n.contains("bumper") {
        return Bumper;
    }
    if n.contains("trigger") {
        return Trigger;
    }
    if n.contains("start")
        || n.contains("back")
        || n.contains("select")
        || n.contains("option")
        || n.contains("share")
        || n.contains("create")
        || n.contains("plus")
        || n.contains("minus")
    {
        return Menu;
    }
    match n.as_str() {
        "a_button" => return FaceA,
        "b_button" => return FaceB,
        "x_button" => return FaceX,
        "y_button" => return FaceY,
        _ => {}
    }
    // The secondary shell piece (DualSense: the black inner piece).
    if n.contains("bottom") {
        return ShellSecondary;
    }
    // top/mid shells, a battery cover, anything else → main shell.
    ShellMain
}

/// Coarse **occlusion object** id for x-ray grouping. The x-ray ghost measures
/// each mesh part's visible-vs-total footprint, but a stick is modelled as
/// three separate meshes (dome + cap + rim): the cap covering its *own* dome
/// makes the dome read as "hidden" and ghosts it, even though the stick as a
/// whole is plainly on camera — and it strobes at the covering edge. Collapsing
/// the three stick meshes into one object means self-occlusion inside the stick
/// never trips x-ray; only the whole stick going behind the body drops its
/// combined visibility below threshold. Every other part stays its own object
/// (keyed by `part_index`), so unrelated parts still ghost independently.
pub fn xray_object_for_part(name: &str, part_index: usize) -> u32 {
    use MaterialGroup::*;
    match group_for_part(name) {
        LeftDome | LeftCap | LeftRim => u32::MAX,
        RightDome | RightCap | RightRim => u32::MAX - 1,
        _ => part_index as u32,
    }
}

// ── X-ray ghost styling ───────────────────────────────────────────────────────

/// An input **class**, used to style an x-ray ghost so occluded inputs of
/// different kinds stay distinguishable. The scheme colours cannot do it: the
/// highlight blends a part's ALBEDO toward one shared accent, so at full glow a
/// bumper and a trigger converge on the same colour and two overlapping
/// occluded face buttons merge into one blob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum InputClass {
    Other = 0,
    /// An analog trigger — an axis, not a button.
    Trigger = 1,
    Bumper = 2,
    Face = 3,
    Dpad = 4,
    Stick = 5,
    Menu = 6,
    Logo = 7,
    Touchpad = 8,
    Shell = 9,
    /// A rear/side button — paddles, a Joy-Con's rail SL/SR.
    BackSide = 10,
}

impl InputClass {
    /// The class of a part's material group.
    pub fn for_group(group: MaterialGroup) -> Self {
        use MaterialGroup::*;
        match group {
            Trigger => InputClass::Trigger,
            Bumper => InputClass::Bumper,
            BackSide => InputClass::BackSide,
            FaceA | FaceB | FaceX | FaceY => InputClass::Face,
            Dpad => InputClass::Dpad,
            LeftDome | LeftCap | LeftRim | RightDome | RightCap | RightRim => InputClass::Stick,
            Menu => InputClass::Menu,
            Logo => InputClass::Logo,
            Touchpad => InputClass::Touchpad,
            ShellMain | ShellSecondary | Led | Mic => InputClass::Shell,
        }
    }

    /// The class of a part, by its `.obj` name.
    pub fn for_part(name: &str) -> Self {
        Self::for_group(group_for_part(name))
    }

    /// The class's hue offset from the highlight colour: a signed angle in
    /// degrees (positive = toward violet, negative = toward orange/red).
    ///
    /// Applied as a hue rotation, which preserves the accent's saturation and
    /// lightness, so the palette the user picked (the style's `accent`) sets the
    /// look and every class stays a relative of it — the ghosts read as a
    /// family, and any accent keeps working.
    ///
    /// The ten offsets below sit on a 30° grid with the four face buttons
    /// (which share the `Face` class and are spread by [`Self::face_extra_deg`])
    /// taking 0/90/180/270, so **no two classes can land within 30° of each
    /// other** — the test `every_ghost_class_gets_a_distinct_hue` checks that,
    /// because a palette that only looks spread on paper is worth nothing.
    ///
    /// A trigger and a bumper sit shoulder to shoulder at the top of the pad and
    /// are the pair most likely to be occluded together, so they are exactly
    /// opposite (180°).
    pub fn hue_offset_deg(self) -> f32 {
        match self {
            InputClass::Trigger => 210.0,
            InputClass::Bumper => 30.0,
            // 150° from the bumper it sits behind on the grip, so the shoulder
            // row and the rear row read apart.
            InputClass::BackSide => 150.0,
            // The four faces rotate from this by 90° each.
            InputClass::Face => 0.0,
            InputClass::Dpad => 60.0,
            InputClass::Stick => 120.0,
            InputClass::Menu => 240.0,
            InputClass::Logo => 300.0,
            InputClass::Touchpad => 330.0,
            // Shells and the mic are never active, so never ghosted; the
            // identity keeps them the accent if that ever changes.
            InputClass::Shell | InputClass::Other => 0.0,
        }
    }

    /// Extra rotation for the four face buttons, which share one class (and so
    /// one offset) but are the parts whose outlines overlap most: A/B/X/Y on a
    /// pad seen from the front all sit on top of one another.
    pub fn face_extra_deg(group: MaterialGroup) -> f32 {
        match group {
            MaterialGroup::FaceB => 90.0,
            MaterialGroup::FaceX => 180.0,
            MaterialGroup::FaceY => 270.0,
            _ => 0.0,
        }
    }

    /// This class's hatch frequency, in screen pixels per dash cycle. Distinct
    /// per class (see the shader): a coarse stripe against a fine one reads as
    /// "two things" where the same stripe over the same stripe reads as one.
    /// The 1.35 ratio is comfortably visible at a 96 px node width.
    pub fn hatch_freq_px(self) -> f32 {
        match self {
            InputClass::Trigger => 26.0,
            InputClass::Bumper => 19.0,
            // Deliberately far from Bumper's 19 px: a paddle's ghost is most
            // often seen beside a bumper's, and two stripes at 16 px over
            // 19 px read as one.
            InputClass::BackSide => 44.0,
            InputClass::Face => 14.0,
            InputClass::Dpad => 10.5,
            InputClass::Stick => 8.0,
            InputClass::Menu => 6.0,
            InputClass::Logo => 4.5,
            InputClass::Touchpad => 34.0,
            InputClass::Shell => 48.0,
            InputClass::Other => 22.0,
        }
    }

    /// This class's drift period in seconds — how fast its dashes march.
    ///
    /// Distinct per class, like [`Self::hatch_freq_px`], and for the same
    /// reason: two overlapping ghosts at one speed and one spacing are one
    /// stripe, while 14 px against 19 px reads as two. The trigger is the
    /// fastest: its pull already drives the highlight's intensity, so a fast
    /// pulse on top of a pull-scaled glow marks a lever being moved, where a
    /// bumper's press is binary.
    pub fn hatch_speed(self) -> f32 {
        match self {
            InputClass::Trigger => 0.5,
            InputClass::Bumper => 1.0,
            InputClass::BackSide => 0.75,
            InputClass::Face => 1.5,
            InputClass::Dpad => 2.5,
            InputClass::Stick => 3.5,
            InputClass::Menu => 4.5,
            InputClass::Logo => 5.5,
            InputClass::Touchpad => 7.0,
            InputClass::Shell => 9.0,
            InputClass::Other => 6.0,
        }
    }
}

/// Seed colours for the per-group X-ray ghost palette, keyed by [`MaterialGroup`].
///
/// The defaults ARE the class hues the effect was built on, read off `accent` —
/// the colour the viewer's ghosts are actually rotated from, so the editor shows
/// the colour a group will fall back to and not a stock one the user's accent has
/// already moved. A trigger at −150° from the stock amber and a bumper at +150°
/// come out teal and magenta, which is what made the two distinguishable in the
/// first place. Seeding the editor with them means a user sees the separation the
/// effect promises and can retune it, rather than starting from a flat field of
/// the accent and wondering why nothing looks different.
pub fn xray_color_defaults(accent: [f32; 3]) -> Scheme {
    let mut s = [[0u8; 4]; N_GROUPS];
    for g in 0..N_GROUPS {
        let g = MaterialGroup::from_index(g);
        let c = hue_rotate(accent, ghost_hue_deg(InputClass::for_group(g), g));
        s[g as usize] = [
            (c[0] * 255.0).round() as u8,
            (c[1] * 255.0).round() as u8,
            (c[2] * 255.0).round() as u8,
            255,
        ];
    }
    s
}

/// A built-in X-ray ghost palette that colours the four face buttons the way a
/// console family colours them. Only the faces are set: every other group keeps
/// the highlight accent turned by its input class, so picking one of these adds
/// a convention without erasing the class separation the effect was built on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaceColourPreset {
    /// Stable param key, used as `face:<key>` in the preset dropdown.
    pub key: &'static str,
    /// The dropdown's word for it.
    pub label: &'static str,
    /// What the dropdown says it does.
    pub tip: &'static str,
    /// The ghost colours, in group order: A (south), B (east), X (west), Y (north).
    pub faces: [[u8; 3]; 4],
}

impl FaceColourPreset {
    /// This preset as an `xray_colors` map: the four face groups, nothing else.
    pub fn colours(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut m = serde_json::Map::new();
        for (&g, c) in [
            MaterialGroup::FaceA,
            MaterialGroup::FaceB,
            MaterialGroup::FaceX,
            MaterialGroup::FaceY,
        ]
        .iter()
        .zip(self.faces)
        {
            m.insert(g.key().to_string(), serde_json::json!([c[0], c[1], c[2]]));
        }
        m
    }
}

/// The built-in face-colour presets, in dropdown order.
///
/// Each family disagrees about which button is which colour, and that is the
/// whole point of having three: an Xbox player reading the ghosts sees green
/// where the letter says A, a PlayStation player sees blue there, a Nintendo
/// (SNES) player sees red. The values are the consoles' own symbol colours,
/// lifted a little toward the brightness a ghost is drawn at, since a ghost is
/// translucent over the shell rather than a moulded plastic cap.
pub const FACE_COLOUR_PRESETS: &[FaceColourPreset] = &[
    FaceColourPreset {
        key: "xbox",
        label: "xbox faces",
        tip: "A green, B red, X blue, Y yellow — the Xbox button colours.",
        faces: [[46, 204, 113], [240, 71, 71], [61, 139, 255], [250, 210, 60]],
    },
    FaceColourPreset {
        key: "ds4",
        label: "DS4 faces",
        tip: "Cross blue, Circle red, Square pink, Triangle green — the\n\
              PlayStation symbol colours, on the faces as this viewer names them.",
        faces: [[64, 156, 255], [255, 82, 82], [236, 96, 188], [86, 214, 128]],
    },
    FaceColourPreset {
        key: "nintendo",
        label: "nintendo faces",
        tip: "A red, B purple, X yellow, Y green — the SNES button colours,\n\
              which is where Nintendo's own colour way comes from.",
        faces: [[226, 74, 74], [110, 96, 235], [244, 197, 66], [80, 190, 96]],
    },
];

/// The built-in face-colour preset with this key (`xbox` / `ds4` / `nintendo`).
pub fn face_colour_preset(key: &str) -> Option<&'static FaceColourPreset> {
    FACE_COLOUR_PRESETS.iter().find(|p| p.key == key)
}

/// Build an [`XrayColours`](crate::model::XrayColours) from a
/// `"group" → [r, g, b(, a)]` map (the shape of the node's `xray_colors` param
/// and of a pin's override).
pub fn xray_colors_from_map(
    map: &serde_json::Map<String, serde_json::Value>,
) -> crate::model::XrayColours {
    let mut out = crate::model::XrayColours::default();
    for g in MaterialGroup::ALL {
        if let Some(arr) = map.get(g.key()).and_then(|v| v.as_array()) {
            if arr.len() >= 3 {
                let c = [
                    arr[0].as_f64().unwrap_or(0.0) as u8,
                    arr[1].as_f64().unwrap_or(0.0) as u8,
                    arr[2].as_f64().unwrap_or(0.0) as u8,
                ];
                out.set[g as usize] = true;
                out.colour[g as usize] = [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0];
            }
        }
    }
    out
}

/// The ghost's class hue: the class's offset plus the extra rotation that
/// spreads the four face buttons, which share one class and overlap on screen
/// more than any other parts do.
///
/// A part's class comes from its material group and nothing else. It must not
/// be inferred from which analog signal is currently strongest: pressing a
/// bumper while squeezing a trigger would then repaint the bumper's ghost in
/// the trigger's colour, which is the opposite of the separation this is for.
pub fn ghost_hue_deg(class: InputClass, group: MaterialGroup) -> f32 {
    class.hue_offset_deg() + InputClass::face_extra_deg(group)
}

/// Rotate `c` (0..1 RGB) around the hue axis by `deg`, leaving lightness and
/// saturation exactly as they were.
///
/// Through HSL, deliberately: a hue-rotation matrix (the YIQ form) preserves
/// luminance only while no channel leaves the gamut, and its coefficients are
/// fiddly enough that a transposed row silently shifts brightness by a third.
/// Here the lightness `l` and the chroma half-span `a` are read off the input
/// and handed straight back to the same HSL→RGB formula with only `h` changed,
/// so "the accent's brightness survives every class" is true by construction
/// and needs no clamp — `l ± a` is always in range.
///
/// The one real limitation: a **grey** accent has no hue, so every class
/// rotates to the same colour and the hue cue collapses. That is why the effect
/// bundles the contour and the per-class dashing, which separate classes with
/// no colour at all.
pub fn hue_rotate(c: [f32; 3], deg: f32) -> [f32; 3] {
    if deg.abs() < 1e-3 {
        return c;
    }
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let d = max - min;
    let l = (max + min) * 0.5;
    // Achromatic: no hue to turn.
    if d < 1e-6 {
        return c;
    }
    // Standard hue sectors, in degrees.
    let h = if max == c[0] {
        ((c[1] - c[2]) / d + if c[1] < c[2] { 6.0 } else { 0.0 }) * 60.0
    } else if max == c[1] {
        ((c[2] - c[0]) / d + 2.0) * 60.0
    } else {
        ((c[0] - c[1]) / d + 4.0) * 60.0
    };
    let h = (h + deg).rem_euclid(360.0);
    // HSL → RGB (the CSS form). `a = s·min(l, 1−l)` reduces to `d/2` for the
    // s derived from this same max/min pair, which is why the chroma carries
    // over untouched.
    let a = d * 0.5;
    let f = |n: f32| {
        let k = (n + h / 30.0) % 12.0;
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [f(0.0), f(8.0), f(4.0)].map(|v| v.clamp(0.0, 1.0))
}

/// Neutral distinct-grey palette used when a model has no tuned default.
/// Order MUST match the `MaterialGroup` discriminants.
/// Widen an RGB table to the RGBA [`Scheme`] (opaque).
const fn with_alpha(rgb: [[u8; 3]; N_GROUPS]) -> Scheme {
    let mut out = [[0u8; 4]; N_GROUPS];
    let mut i = 0;
    while i < N_GROUPS {
        out[i] = [rgb[i][0], rgb[i][1], rgb[i][2], 255];
        i += 1;
    }
    out
}

const NEUTRAL: Scheme = with_alpha([
    [46, 47, 52], // ShellMain
    [46, 47, 52], // ShellSecondary — matches main by default
    [64, 64, 64], // Led — cloudy plastic strip (grey, lit by the live relay)
    [38, 39, 44], // Touchpad
    [72, 74, 82], // FaceA
    [72, 74, 82], // FaceB
    [72, 74, 82], // FaceX
    [72, 74, 82], // FaceY
    [56, 58, 65], // Dpad
    [62, 64, 71], // Menu
    [50, 51, 57], // Bumper
    [50, 51, 57], // Trigger
    [34, 35, 39], // LeftDome
    [62, 64, 71], // LeftCap
    [40, 41, 46], // LeftRim
    [34, 35, 39], // RightDome
    [62, 64, 71], // RightCap
    [40, 41, 46], // RightRim
    [82, 84, 92], // Logo
    MIC_COLOR,    // Mic
    [50, 51, 57], // BackSide — paddles/rail buttons, mid-dark
]);

/// Set every group in `groups` to opaque `c` (palettes stay RGB; alpha is a
/// user-edit / fxcol concept).
fn put(s: &mut Scheme, groups: &[MaterialGroup], c: [u8; 3]) {
    for g in groups {
        s[*g as usize] = [c[0], c[1], c[2], 255];
    }
}

/// The built-in per-model palette (the fallback / seed for
/// [`DEFAULT_SCHEME_FILE`]). Unknown models fall back to [`NEUTRAL`].
pub fn builtin_scheme(model: &str) -> Scheme {
    use MaterialGroup::*;
    let faces = [FaceA, FaceB, FaceX, FaceY];
    let sticks = [LeftDome, RightDome];
    let caps = [LeftCap, RightCap];
    let rims = [LeftRim, RightRim];
    let mut s = NEUTRAL;
    match model {
        // White main shell, black secondary shell, blue lightbar, dark
        // buttons/sticks, soft-white touchpad/bumpers/triggers.
        "DualSense" => {
            put(&mut s, &[ShellMain], SOFT_WHITE);
            put(&mut s, &[ShellSecondary], [40, 41, 46]);
            put(&mut s, &[Led], [64, 64, 64]);
            put(&mut s, &[Touchpad, Bumper, Trigger], SOFT_WHITE);
            put(&mut s, &faces, [58, 60, 68]);
            put(&mut s, &[Dpad], [52, 54, 61]);
            put(&mut s, &[Menu], [92, 94, 102]);
            put(&mut s, &[Logo], [70, 72, 80]);
            put(&mut s, &sticks, [38, 39, 44]);
            put(&mut s, &caps, [38, 39, 44]);
            put(&mut s, &rims, [40, 41, 46]);
        }
        // Matte black body; has a lightbar between touchpad and sticks.
        "DualShock 4" => {
            put(&mut s, &[ShellMain, ShellSecondary], [40, 42, 48]);
            put(&mut s, &[Led], [64, 64, 64]);
            put(&mut s, &[Touchpad], [46, 48, 54]);
            put(&mut s, &[Bumper, Trigger], [46, 48, 54]);
            put(&mut s, &sticks, [30, 31, 35]);
            put(&mut s, &caps, [58, 60, 67]);
            put(&mut s, &rims, [34, 35, 40]);
        }
        // Black body, grey buttons; no lightbar (bottom matches top).
        "Switch Pro" | "Left Joycon" | "Right Joycon" | "Joycon Grip" => {
            put(&mut s, &[ShellMain, ShellSecondary], [36, 37, 41]);
            put(&mut s, &[Touchpad], [38, 39, 44]);
            put(&mut s, &faces, [58, 60, 67]);
            put(&mut s, &[Menu], [62, 64, 71]);
            put(&mut s, &[Bumper, Trigger], [42, 43, 49]);
            put(&mut s, &sticks, [30, 31, 35]);
            put(&mut s, &caps, [56, 58, 65]);
        }
        // Black body, its two trackpads a shade lighter; no lightbar.
        "Steam Controller" => {
            put(&mut s, &[ShellMain, ShellSecondary, Led], [36, 37, 41]);
            put(&mut s, &[Touchpad], [44, 45, 51]);
            put(&mut s, &faces, [58, 60, 67]);
            put(&mut s, &[Menu], [62, 64, 71]);
            put(&mut s, &[Logo], [70, 72, 80]);
            put(&mut s, &[Bumper, Trigger], [42, 43, 49]);
            put(&mut s, &sticks, [30, 31, 35]);
            put(&mut s, &caps, [56, 58, 65]);
        }
        // Black plastic, translucent-grey sticks.
        "Xbox One" | "Xbox 360" => {
            put(&mut s, &[ShellMain, ShellSecondary], [38, 40, 45]);
            put(&mut s, &[Touchpad], [40, 41, 46]);
            put(&mut s, &faces, [64, 66, 74]);
            put(&mut s, &[Menu], [58, 60, 67]);
            put(&mut s, &[Bumper, Trigger], [46, 48, 54]);
            put(&mut s, &sticks, [32, 33, 37]);
            put(&mut s, &caps, [58, 60, 67]);
            put(&mut s, &[Logo], [84, 86, 94]);
        }
        // Classic indigo shell; the A button is famously green.
        "Gamecube" | "Wavebird" => {
            put(&mut s, &[ShellMain, ShellSecondary], [78, 66, 120]);
            put(&mut s, &faces, [70, 60, 108]);
            put(&mut s, &[FaceA], [96, 150, 128]);
            put(&mut s, &[Touchpad], [62, 52, 96]);
            put(&mut s, &[Dpad, Menu, Bumper, Trigger], [70, 60, 108]);
            put(&mut s, &[Logo], [90, 78, 132]);
            put(&mut s, &sticks, [46, 40, 72]);
            put(&mut s, &caps, [70, 60, 108]);
            put(&mut s, &rims, [58, 50, 90]);
        }
        _ => {}
    }
    // Paddles start life in the bumpers' colour — the picture every model drew
    // before the group split — and the editor can move them off it from here.
    let shoulders = s[Bumper as usize];
    s[BackSide as usize] = shoulders;
    s
}

/// The default per-group scheme for a model: the model folder's editable
/// [`DEFAULT_SCHEME_FILE`] overlaid on the built-in palette, falling back to the
/// built-in palette when the file is absent. Cached per model (edits require an
/// app restart, like the mesh cache).
static SCHEME_CACHE: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, Scheme>>,
> = std::sync::OnceLock::new();

fn scheme_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, Scheme>> {
    SCHEME_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// The finishes a model's own palette authors, cached beside its colours: the
/// same file answers both questions.
static FINISH_CACHE: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, Finishes>>,
> = std::sync::OnceLock::new();

fn finish_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, Finishes>> {
    FINISH_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Drop all cached per-model palettes - the colours AND the finishes a model's
/// `colors.fxcol` authors, which come from the same file (e.g. when the user
/// models directory changes and a same-named model may now shadow a bundled one).
pub fn clear_scheme_cache() {
    if let Ok(mut c) = scheme_cache().lock() {
        c.clear();
    }
    if let Ok(mut c) = finish_cache().lock() {
        c.clear();
    }
}

pub fn default_scheme(model: &str) -> Scheme {
    if let Ok(c) = scheme_cache().lock() {
        if let Some(s) = c.get(model) {
            return *s;
        }
    }
    let mut scheme = builtin_scheme(model);
    if let Some(map) = load_model_fxcol(model) {
        apply_fxcol_map(&mut scheme, &map);
    }
    if let Ok(mut c) = scheme_cache().lock() {
        c.insert(model.to_string(), scheme);
    }
    scheme
}

/// Read a model's `colors.fxcol` into a `key → value` map, if present.
/// Resolves through the model source tiers (user dir → disk assets →
/// embedded), so a user-directory model's palette wins.
fn load_model_fxcol(model: &str) -> Option<serde_json::Map<String, serde_json::Value>> {
    let text = crate::model::callback::model_file(model, DEFAULT_SCHEME_FILE)?;
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()?
        .as_object()
        .cloned()
}

/// The finishes a model's own palette authors: what its groups fall back to
/// before a patch says otherwise. Every group starts at this viewer's base with
/// the family's printed-marks default for the model, and anything the model's
/// [`DEFAULT_SCHEME_FILE`] writes under `"<group>@finish"` lands on top - so a
/// bundled or downloaded model can ship the plastic it is really made of: a
/// shell that is polished rather than flat, shoulders that print their legends,
/// legends in an ink of their own. An entry naming only some fields leaves the
/// rest at that default, and a model with no such entries draws exactly as it
/// always did. Cached per model, like [`default_scheme`].
pub fn default_finishes(model: &str) -> Finishes {
    if let Ok(c) = finish_cache().lock() {
        if let Some(f) = c.get(model) {
            return *f;
        }
    }
    let mut fin = [Finish::BASE; N_GROUPS];
    for (i, f) in fin.iter_mut().enumerate() {
        let g = MaterialGroup::from_index(i);
        f.marks = prints_marks_by_default(model, g);
    }
    if let Some(map) = load_model_fxcol(model) {
        apply_fxcol_finishes(&mut fin, &map);
    }
    if let Ok(mut c) = finish_cache().lock() {
        c.insert(model.to_string(), fin);
    }
    fin
}

/// Overlay every `"<group>@finish"` entry of a `.fxcol` map onto a set of
/// finishes. A name that is no group is ignored, the way an unknown colour is;
/// every group, the fixed mic capsule included, can be given a finish here, since
/// a model's author writing one is a deliberate act rather than an editor that
/// offers it.
fn apply_fxcol_finishes(
    fin: &mut Finishes,
    map: &serde_json::Map<String, serde_json::Value>,
) {
    for (k, v) in map {
        let Some(stem) = k.strip_suffix(FINISH_SUFFIX) else {
            continue;
        };
        let Some(g) = MaterialGroup::ALL.iter().copied().find(|m| m.key() == stem) else {
            continue;
        };
        if let Some(arr) = v.as_array() {
            fin[g as usize] = finish_from_arr(arr, fin[g as usize]);
        }
    }
}

/// Overlay a `key → [r,g,b]` / `[r,g,b,a]` map onto a scheme (only the
/// editable [`ROWS`] groups; missing keys keep the built-in value; a missing
/// alpha means opaque).
fn apply_fxcol_map(scheme: &mut Scheme, map: &serde_json::Map<String, serde_json::Value>) {
    for (_, groups) in ROWS {
        for &g in *groups {
            if let Some(arr) = map.get(g.key()).and_then(|v| v.as_array()) {
                if arr.len() >= 3 {
                    scheme[g as usize] = [
                        arr[0].as_u64().unwrap_or(0) as u8,
                        arr[1].as_u64().unwrap_or(0) as u8,
                        arr[2].as_u64().unwrap_or(0) as u8,
                        arr.get(3).and_then(|v| v.as_u64()).unwrap_or(255) as u8,
                    ];
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::callback::XrayStyle;

    /// A model's own palette can author its materials: `"<group>@finish"` entries
    /// land on their group, absent fields keep the family default, and a name that
    /// is no group is ignored the way an unknown colour is.
    #[test]
    fn a_palette_authors_its_materials() {
        let map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(
            r#"{
                "bumper": [14, 14, 14],
                "bumper@finish": [1.0, 1.0, 1.0, false],
                "shell@finish": [0.75, 0.44, 1.0, true, 0.09, 0.09, 0.09, 1.0],
                "trigger@finish": [0.5],
                "nonsense@finish": [1.0, 1.0, 1.0, true]
            }"#,
        )
        .expect("a palette");
        let mut fin = [Finish::BASE; N_GROUPS];
        for (i, f) in fin.iter_mut().enumerate() {
            f.marks = prints_marks_by_default("Steam Controller", MaterialGroup::from_index(i));
        }
        apply_fxcol_finishes(&mut fin, &map);
        let b = fin[MaterialGroup::Bumper as usize];
        assert_eq!((b.gloss, b.polish, b.art), (1.0, 1.0, 1.0), "{b:?}");
        assert!(!b.marks, "a palette that says no printing still says so");
        assert_eq!(b.mark_col, [0.0; 4], "no ink named: the part's own tone");
        // The print's ink rides in the same array, and it is the eighth component.
        assert_eq!(
            fin[MaterialGroup::ShellMain as usize].mark_col,
            [0.09, 0.09, 0.09, 1.0]
        );
        // One field named, every other left where the family put it.
        let t = fin[MaterialGroup::Trigger as usize];
        assert_eq!(t.gloss, 0.5);
        assert_eq!((t.polish, t.art), (Finish::BASE.polish, Finish::BASE.art));
        assert!(!t.marks);
        // The colour side is untouched by all this: a finish entry is no colour.
        let mut scheme = [[0u8; 4]; N_GROUPS];
        apply_fxcol_map(&mut scheme, &map);
        assert_eq!(scheme[MaterialGroup::Bumper as usize], [14, 14, 14, 255]);
        assert_eq!(scheme[MaterialGroup::Trigger as usize], [0, 0, 0, 0]);
    }

    /// The wiring, on a real file: the bundled Steam Controller's palette authors
    /// its materials, read through the same tiers the viewer uses (user dir → disk
    /// assets → the copy embedded in the binary). A palette whose finishes stop
    /// parsing shows up here rather than in a screenshot.
    #[test]
    fn a_bundled_palette_authors_materials() {
        let mut plain = [Finish::BASE; N_GROUPS];
        for (i, f) in plain.iter_mut().enumerate() {
            f.marks = prints_marks_by_default("Steam Controller", MaterialGroup::from_index(i));
        }
        let fin = default_finishes("Steam Controller");
        assert_ne!(fin, plain, "the palette's @finish entries were not read");
        // The artwork share is authored up, which is what lets this pad's printing
        // reach it at all (a mark needs artwork above 0), while the shoulders and
        // the d-pad stay bare.
        assert!(fin[MaterialGroup::FaceA as usize].art > 0.0);
        assert!(!fin[MaterialGroup::Bumper as usize].marks);
        assert!(!fin[MaterialGroup::Dpad as usize].marks);
        // A model whose palette names no finishes keeps the family defaults alone.
        let mut plain_ds = [Finish::BASE; N_GROUPS];
        for (i, f) in plain_ds.iter_mut().enumerate() {
            f.marks = prints_marks_by_default("DualSense", MaterialGroup::from_index(i));
        }
        assert_eq!(
            default_finishes("DualSense"),
            plain_ds,
            "a palette that authors nothing gained something"
        );
    }

    /// The printed marks a group starts with, which is what the pads really
    /// carry: no family's arrows on a d-pad (those are mouldings, not printing),
    /// no legend on a DualSense's or a Joy-Con's menu pills (those pads put the
    /// create/options or +/− icon on the SHELL above the button), and a mark on
    /// everything else — including the words on shoulders, triggers and paddles.
    #[test]
    fn the_printed_defaults_leave_the_dpad_and_shell_legends_bare() {
        use MaterialGroup::*;
        for model in ["Xbox One", "DualSense", "Steam Controller", "Left Joycon", "Switch Pro"] {
            assert!(!prints_marks_by_default(model, Dpad), "{model} prints its d-pad");
            // A shoulder or trigger is printed on a real pad, but the viewer's
            // parts are big and close, so the word reads as a decal: off until
            // asked for.
            for g in [Bumper, Trigger] {
                assert!(!prints_marks_by_default(model, g), "{model} words its {g:?} by default");
            }
            for g in [BackSide, Logo, FaceA, ShellMain] {
                assert!(prints_marks_by_default(model, g), "{model} hides {g:?} by default");
            }
            let pill_on_the_shell = matches!(model, "DualSense" | "Left Joycon" | "Right Joycon");
            assert_eq!(
                prints_marks_by_default(model, Menu),
                !pill_on_the_shell,
                "{model}'s menu pills"
            );
        }
    }

    /// The d-pad has no mark of the family's to print, switched on or off: its
    /// arms are moulded parts of one cross, and the icon set's arrows are
    /// pictograms of that whole shape. A user who wants printing there loads a
    /// `@mark` file, which is the only thing that reaches those arms.
    #[test]
    fn the_dpad_prints_nothing_of_its_own() {
        use MaterialGroup::*;
        assert!(!has_builtin_marks(Dpad));
        for g in [FaceA, Menu, Logo, Bumper, Trigger, BackSide] {
            assert!(has_builtin_marks(g), "{g:?} has marks to print");
        }
        for model in ["Xbox One", "DualSense", "Steam Controller", "Left Joycon", "Switch Pro"] {
            for pin in ["dpad", "dpad_up", "dpad_down", "dpad_left", "dpad_right"] {
                assert!(family_mark(model, pin).is_none(), "{model} prints {pin}");
            }
            // Every other mark the part map can name still prints, so this is a
            // d-pad rule and not the lookup failing.
            for pin in ["btn_south", "btn_start", "btn_guide", "btn_lb", "btn_paddle_l1"] {
                assert!(family_mark(model, pin).is_some(), "{model} lost {pin}");
            }
        }
    }

    /// Both spellings of a rear paddle answer, because which spelling a model
    /// uses depends on the layout its folder was authored in.
    ///
    /// A fork-layout model has its parts renamed on the way in
    /// (`obj::SDL_PART_NAMES`), and SDL's numbers run right-upper, left-upper,
    /// right-lower, left-lower — so the Steam Controller arrives as
    /// `paddle_r1`/`paddle_l1`/`paddle_r2`/`paddle_l2`. A model in the original
    /// layout keeps the bare numbers, which there count by grip rail: the bundled
    /// Left Joycon's only `paddle` meshes are `paddle1`/`paddle3` (its SL and SR),
    /// and the right half's are `paddle2`/`paddle4`. Guessing one convention for
    /// both puts a label on the wrong hand, or on no hand at all.
    #[test]
    fn both_paddle_spellings_answer_to_their_pins() {
        for (part, pin) in [
            ("paddle_l1", "btn_paddle_l1"),
            ("paddle_r1", "btn_paddle_r1"),
            ("paddle_l2", "btn_paddle_l2"),
            ("paddle_r2", "btn_paddle_r2"),
            ("paddle1", "btn_paddle_l1"),
            ("paddle3", "btn_paddle_l2"),
            ("paddle2", "btn_paddle_r1"),
            ("paddle4", "btn_paddle_r2"),
        ] {
            assert_eq!(icon_pin_for_part(part), Some(pin), "{part}");
        }
    }

    /// Which controls a family labels in TYPE, checked across the skins: every
    /// family has a word for its shoulders, triggers and rear paddles (the icons
    /// for those pins wind the word into the plate and give nothing back), and no
    /// family gets a word where it has a drawing.
    #[test]
    fn every_family_words_its_shoulders_and_paddles() {
        use crate::canvas::remapper_icons::Skin;
        for (skin, model) in [
            (Skin::Xbox, "Xbox One"),
            (Skin::Playstation, "DualSense"),
            (Skin::Playstation, "DualShock 4"),
            (Skin::SwitchPro, "Switch Pro"),
            (Skin::SwitchPro, "Left Joycon"),
            (Skin::Steam, "Steam Controller"),
        ] {
            assert_eq!(crate::canvas::remapper_icons::skin_for_model(model), skin, "{model}");
            for pin in [
                "btn_lb",
                "btn_rb",
                "left_trigger",
                "right_trigger",
                "btn_paddle_l1",
                "btn_paddle_r1",
                "btn_paddle_l2",
                "btn_paddle_r2",
            ] {
                assert!(mark_text(model, pin).is_some(), "{model} has no word for {pin}");
            }
            // The face, the menu pills, the d-pad and the home button are drawings.
            for pin in ["btn_south", "btn_north", "btn_start", "btn_back", "btn_guide", "dpad_up"] {
                assert!(mark_text(model, pin).is_none(), "{model} words {pin}, which has a drawing");
            }
            // A family mark exists for every word pin too, so a family that later
            // gets a recoverable icon can drop the word and keep the mark.
            for pin in ["btn_lb", "left_trigger", "btn_paddle_l1"] {
                assert!(family_mark(model, pin).is_some(), "{model} has no mark for {pin}");
            }
        }
    }

    /// The artwork key a pin gets says which of the two it is: a word where the
    /// family labels in type, a drawing where it has one.
    #[test]
    fn the_family_mark_names_words_and_drawings_apart() {
        assert_eq!(
            family_mark("Xbox One", "btn_lb").as_deref(),
            Some("text:LB"),
            "a shoulder's word"
        );
        assert_eq!(
            family_mark("Steam Controller", "btn_paddle_l1").as_deref(),
            Some("text:L4"),
            "its paddle is L4"
        );
        assert_eq!(
            family_mark("Left Joycon", "btn_paddle_l1").as_deref(),
            Some("text:SL"),
            "a rail is SL"
        );
        assert_eq!(
            family_mark("DualSense", "btn_south").as_deref(),
            Some("glyph:btn_south"),
            "a face is a drawing"
        );
    }

    #[test]
    fn part_names_map_to_expected_groups() {
        assert_eq!(group_for_part("top_shell"), MaterialGroup::ShellMain);
        assert_eq!(group_for_part("bottom_shell"), MaterialGroup::ShellSecondary);
        assert_eq!(group_for_part("extra"), MaterialGroup::Led);
        assert_eq!(group_for_part("left_cap"), MaterialGroup::LeftCap);
        assert_eq!(group_for_part("right_cap"), MaterialGroup::RightCap);
        assert_eq!(group_for_part("left_ring"), MaterialGroup::LeftRim);
        assert_eq!(group_for_part("right_ring"), MaterialGroup::RightRim);
        assert_eq!(group_for_part("left_stick"), MaterialGroup::LeftDome);
        assert_eq!(group_for_part("right_stick"), MaterialGroup::RightDome);
        assert_eq!(group_for_part("a_button"), MaterialGroup::FaceA);
        assert_eq!(group_for_part("b_button"), MaterialGroup::FaceB);
        assert_eq!(group_for_part("x_button"), MaterialGroup::FaceX);
        assert_eq!(group_for_part("y_button"), MaterialGroup::FaceY);
        assert_eq!(group_for_part("start_button"), MaterialGroup::Menu);
        assert_eq!(group_for_part("guide_button"), MaterialGroup::Logo);
        assert_eq!(group_for_part("dpad_up"), MaterialGroup::Dpad);
        assert_eq!(group_for_part("touchpad"), MaterialGroup::Touchpad);
        assert_eq!(group_for_part("left_trigger"), MaterialGroup::Trigger);
        assert_eq!(group_for_part("left_bumper"), MaterialGroup::Bumper);
        // Paddles and rail buttons are their own colour group, not the bumpers'.
        assert_eq!(group_for_part("paddle1"), MaterialGroup::BackSide);
        assert_eq!(group_for_part("paddle_l2"), MaterialGroup::BackSide);
        assert_eq!(group_for_part("left_bumper"), MaterialGroup::Bumper);
        assert_eq!(group_for_part("battery_cover"), MaterialGroup::ShellMain);
    }

    #[test]
    fn xray_object_groups_stick_meshes() {
        // The three meshes of one stick collapse to a single occlusion object,
        // so a cap covering its own dome can't ghost the stick.
        let l = [
            xray_object_for_part("left_stick", 0),
            xray_object_for_part("left_cap", 1),
            xray_object_for_part("left_ring", 2),
        ];
        assert!(l.iter().all(|&x| x == l[0]), "left stick meshes share one object");
        let r = [
            xray_object_for_part("right_stick", 3),
            xray_object_for_part("right_cap", 4),
            xray_object_for_part("right_ring", 5),
        ];
        assert!(r.iter().all(|&x| x == r[0]), "right stick meshes share one object");
        assert_ne!(l[0], r[0], "left and right sticks are distinct objects");

        // Every non-stick part is its own object (keyed by part index) and can
        // never collide with the stick sentinels (u32::MAX / MAX-1).
        assert_eq!(xray_object_for_part("top_shell", 6), 6);
        assert_eq!(xray_object_for_part("dpad_up", 7), 7);
        assert_ne!(xray_object_for_part("top_shell", 6), l[0]);
    }

    #[test]
    fn ghost_classes_split_the_shoulders_and_the_faces() {
        // The pair that sits shoulder to shoulder at the top of the pad, and
        // the four that overlap in a cluster — the two the effect is for.
        assert_eq!(InputClass::for_part("left_trigger"), InputClass::Trigger);
        assert_eq!(InputClass::for_part("right_trigger"), InputClass::Trigger);
        assert_eq!(InputClass::for_part("left_bumper"), InputClass::Bumper);
        // Rail paddles are their own class, so their ghosts read apart from the
        // bumpers' they sit beside.
        assert_eq!(InputClass::for_part("paddle1"), InputClass::BackSide);
        for (n, c) in [
            ("a_button", InputClass::Face),
            ("b_button", InputClass::Face),
            ("x_button", InputClass::Face),
            ("y_button", InputClass::Face),
            ("dpad_up", InputClass::Dpad),
            ("left_stick", InputClass::Stick),
            ("left_cap", InputClass::Stick),
            ("start_button", InputClass::Menu),
            ("guide_button", InputClass::Logo),
            ("top_shell", InputClass::Shell),
        ] {
            assert_eq!(InputClass::for_part(n), c, "{n}");
        }
    }

    /// The whole point: no two classes that can be ghosted at once may share a
    /// hue, and the closest pair in the set must still be far enough apart to
    /// see at a small node size.
    #[test]
    fn every_ghost_class_gets_a_distinct_hue() {
        let groups = [
            MaterialGroup::Trigger,
            MaterialGroup::Bumper,
            MaterialGroup::BackSide,
            MaterialGroup::FaceA,
            MaterialGroup::FaceB,
            MaterialGroup::FaceX,
            MaterialGroup::FaceY,
            MaterialGroup::Dpad,
            MaterialGroup::LeftDome,
            MaterialGroup::Menu,
            MaterialGroup::Logo,
            MaterialGroup::Touchpad,
        ];
        let hue = |g: MaterialGroup| {
            ghost_hue_deg(InputClass::for_group(g), g).rem_euclid(360.0)
        };
        // No duplicates, including among the four faces (which share a class and
        // are separated only by `face_extra_deg`).
        for i in 0..groups.len() {
            for j in (i + 1)..groups.len() {
                let d = (hue(groups[i]) - hue(groups[j])).abs().min(360.0 - (hue(groups[i]) - hue(groups[j])).abs());
                assert!(
                    d >= 25.0,
                    "{} and {} are only {d:.0}° apart",
                    groups[i].key(),
                    groups[j].key()
                );
            }
        }
        // Trigger against bumper: the pair most often occluded together, so the
        // widest separation available.
        let tb = (hue(MaterialGroup::Trigger) - hue(MaterialGroup::Bumper)).abs();
        assert!(
            tb.rem_euclid(360.0).min(360.0 - tb.rem_euclid(360.0)) >= 150.0,
            "a trigger's ghost must read opposite a bumper's"
        );
    }

    #[test]
    fn ghost_hatch_settings_differ_per_class() {
        // Two overlapping ghosts separated by dashing alone need different
        // frequencies AND different drift speeds.
        for a in [
            InputClass::Trigger,
            InputClass::Bumper,
            InputClass::BackSide,
            InputClass::Face,
            InputClass::Dpad,
            InputClass::Stick,
        ] {
            for b in [
                InputClass::Trigger,
                InputClass::Bumper,
                InputClass::BackSide,
                InputClass::Face,
                InputClass::Dpad,
                InputClass::Stick,
            ] {
                if a == b {
                    continue;
                }
                let fa = a.hatch_freq_px();
                let fb = b.hatch_freq_px();
                let ratio = fa.max(fb) / fa.min(fb);
                assert!(ratio >= 1.25, "{a:?} and {b:?} hatch at {fa}/{fb} px");
                assert_ne!(a.hatch_speed(), b.hatch_speed(), "{a:?} / {b:?} drift");
            }
        }
    }

    /// Lightness = `(max+min)/2`, saturation span = `max−min`. The rotation is
    /// allowed to move neither: the whole point is that the user's accent sets
    /// the look and every class is one of its equals.
    #[test]
    fn hue_rotation_keeps_lightness_and_saturation() {
        let light = |c: [f32; 3]| (c[0].max(c[1]).max(c[2]) + c[0].min(c[1]).min(c[2])) * 0.5;
        let span = |c: [f32; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        let bases = [
            [1.0, 0.77, 0.35], // the node's default accent
            [0.0, 0.0, 0.0],   // black: achromatic
            [1.0, 1.0, 1.0],   // white: achromatic
            [0.5, 0.5, 0.5],   // grey: no hue to turn
            [0.9, 0.05, 0.05], // saturated
            [0.2, 0.3, 0.45],  // dark and cool
            [0.85, 0.86, 0.4],
            [0.02, 0.02, 0.03], // near-black, the worst case for the division
        ];
        let angles = [-210.0, -150.0, 0.0, 30.0, 90.0, 120.0, 180.0, 270.0, 330.0, 359.9];
        for base in bases {
            assert_eq!(hue_rotate(base, 0.0), base, "0° must be the identity");
            for deg in angles {
                let r = hue_rotate(base, deg);
                for ch in r {
                    assert!(
                        (0.0..=1.0).contains(&ch),
                        "{base:?} @ {deg}° left the gamut: {r:?}"
                    );
                }
                assert!(
                    (light(r) - light(base)).abs() < 1e-5,
                    "{base:?} @ {deg}° = {r:?} shifted lightness"
                );
                assert!(
                    (span(r) - span(base)).abs() < 1e-5,
                    "{base:?} @ {deg}° = {r:?} shifted saturation"
                );
            }
        }
    }

    /// A rotation must actually move a chromatic colour — otherwise every class
    /// ghost is the accent and the hue cue does nothing — and must not move an
    /// achromatic one.
    #[test]
    fn hue_rotation_moves_a_hue_and_only_a_hue() {
        let r = hue_rotate([1.0, 0.77, 0.35], 180.0);
        assert!(
            (r[0] - 1.0).abs() > 0.1,
            "180° must move a saturated accent, got {r:?}"
        );
        for grey in [[0.0, 0.0, 0.0], [0.5, 0.5, 0.5], [1.0, 1.0, 1.0]] {
            assert_eq!(hue_rotate(grey, 210.0), grey, "a grey has no hue to turn");
        }
    }

    #[test]
    fn xray_styles_map_to_stable_params_and_zero_the_stock_one() {
        // The param index is what lands in a saved patch, so ALL's order is
        // load-bearing, and `Solid` must leave the shader on its old path.
        assert_eq!(XrayStyle::Solid.outline(), 0.0);
        assert_eq!(XrayStyle::Solid.hatch(), 0.0);
        assert_eq!(XrayStyle::Outline.outline(), 1.0);
        assert_eq!(XrayStyle::Outline.hatch(), 0.0);
        assert_eq!(XrayStyle::OutlineHatch.outline(), 1.0);
        assert_eq!(XrayStyle::OutlineHatch.hatch(), 1.0);
        for (i, s) in XrayStyle::ALL.iter().enumerate() {
            assert_eq!(s.param(), i as f64, "ALL order must match the param index");
        }
    }

    #[test]
    fn the_fill_styles_keep_the_fill_and_number_after_the_shipped_ones() {
        // 0/1/2 shipped in 0.18.3; the fill variants take 3..5 and must not
        // move them, and a "fill" style must keep the outline term at 0 (the
        // hollow contour is the `outline` style's, not this one's).
        assert_eq!(XrayStyle::FillHatch.param(), 3.0);
        assert_eq!(XrayStyle::FillContour.param(), 4.0);
        assert_eq!(XrayStyle::FillContourHatch.param(), 5.0);
        for s in [
            XrayStyle::Solid,
            XrayStyle::FillHatch,
            XrayStyle::FillContour,
            XrayStyle::FillContourHatch,
        ] {
            assert_eq!(s.outline(), 0.0, "{} keeps the fill", s.label());
        }
        assert_eq!(XrayStyle::FillContour.contour(), 1.0);
        assert_eq!(XrayStyle::FillContourHatch.contour(), 1.0);
        assert_eq!(XrayStyle::FillContour.hatch(), 0.0);
        assert_eq!(XrayStyle::FillContourHatch.hatch(), 1.0);
        // The styles that shipped before the contour exists must not light it.
        for s in [
            XrayStyle::Solid,
            XrayStyle::Outline,
            XrayStyle::OutlineHatch,
            XrayStyle::FillHatch,
        ] {
            assert_eq!(s.contour(), 0.0, "{} has no contour", s.label());
        }
    }

    #[test]
    fn all_and_from_index_agree_on_the_group_table() {
        for (i, g) in MaterialGroup::ALL.iter().enumerate() {
            assert_eq!(MaterialGroup::from_index(i), *g);
            assert_eq!(*g as usize, i, "the enum must stay contiguous and ordered");
        }
        // A caller can hand an out-of-range index (a scheme built by an older
        // app); it clamps to the last group rather than panicking. Mic is not
        // the last group any more, so this pins the clamp to the table's end.
        assert_eq!(MaterialGroup::from_index(N_GROUPS + 9), MaterialGroup::ALL[N_GROUPS - 1]);
        assert_eq!(MaterialGroup::ALL[N_GROUPS - 1], MaterialGroup::BackSide);
    }

    #[test]
    fn a_paddle_is_its_own_group_key_and_pill_word() {
        // The group the user asked for: paddles and rail buttons, keyed
        // `back_side` (the param key in `materials` and `xray_colors`), listed
        // in the model palette rows AND in the x-ray colours (it is an input, so
        // it can be ghosted), and with the word in the pill so the swatch is
        // labelled.
        assert_eq!(MaterialGroup::BackSide.key(), "back_side");
        assert!(MaterialGroup::INPUT_GROUPS.contains(&MaterialGroup::BackSide));
        assert!(ROWS.iter().any(|(_, gs)| gs.contains(&MaterialGroup::BackSide)));
        assert_eq!(
            crate::canvas::viewer::c3d_material_mark(MaterialGroup::BackSide).1,
            "back/side"
        );
        // A paddle lands in it and a bumper does not.
        assert_eq!(group_for_part("paddle3"), MaterialGroup::BackSide);
        assert_eq!(group_for_part("right_bumper"), MaterialGroup::Bumper);
    }

    #[test]
    fn the_xray_opacity_range_floors_ceils_orders_and_fades_out() {
        use crate::model::XrayOpacity;
        let op = XrayOpacity { min: 0.25, max: 0.60 };
        // A light pull and above sits on the line between the floor and the
        // ceiling; the fade is 1 there.
        assert!((op.alpha(0.5) - 0.425).abs() < 1e-6, "mid-activity: {}", op.alpha(0.5));
        assert!((op.alpha(1.0) - 0.60).abs() < 1e-6);
        // A min dragged past the max cannot invert the range.
        let flipped = XrayOpacity { min: 0.8, max: 0.2 };
        assert!(flipped.alpha(1.0) >= flipped.alpha(0.5));
        // The whole point of the floor, and the point of the fade with it: a
        // light pull reads, and a release fades to nothing (no snap-to-floor
        // then a hard cut).
        let d = XrayOpacity::default();
        assert!(d.alpha(0.35) > 0.2, "a third of a pull must read: {}", d.alpha(0.35));
        assert!(d.alpha(0.03) < 0.05, "a releasing part fades out: {}", d.alpha(0.03));
        assert!(d.alpha(0.10) < d.alpha(0.20), "the fade is monotonic through the tail");
        assert_eq!(d.alpha(0.0), 0.0, "nothing at all at no activity");
        // Clamped at both ends.
        assert_eq!(d.alpha(-1.0), 0.0);
        assert!((d.alpha(2.0) - 0.60).abs() < 1e-6);
    }

    #[test]
    fn xray_colours_only_answer_for_groups_that_are_set() {
        use crate::model::XrayColours;
        let mut c = XrayColours::default();
        assert_eq!(c.get(MaterialGroup::Trigger as usize), None);
        c.set[MaterialGroup::Trigger as usize] = true;
        c.colour[MaterialGroup::Trigger as usize] = [0.0, 1.0, 0.0];
        assert_eq!(c.get(MaterialGroup::Trigger as usize), Some([0.0, 1.0, 0.0]));
        assert_eq!(c.get(MaterialGroup::Bumper as usize), None);
        assert_eq!(c.get(N_GROUPS + 5), None, "an out-of-range group is unset");
    }

    #[test]
    fn xray_colour_defaults_separate_the_classes() {
        let amber = [1.0f32, 196.0 / 255.0, 90.0 / 255.0];
        let s = xray_color_defaults(amber);
        assert_eq!(s.len(), N_GROUPS);
        // A trigger's seed and a bumper's are the effect's headline separation:
        // they must be far apart in hue, and neither a grey (a grey carries no
        // hue cue and the effect's whole point is the hue).
        let t = s[MaterialGroup::Trigger as usize];
        let b = s[MaterialGroup::Bumper as usize];
        let spread = |c: [u8; 4]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        assert!(spread(t) > 40 && spread(b) > 40, "seeds must carry hue: {t:?} {b:?}");
        let d = |x: [u8; 4], y: [u8; 4]| {
            ((x[0] as i32 - y[0] as i32).pow(2)
                + (x[1] as i32 - y[1] as i32).pow(2)
                + (x[2] as i32 - y[2] as i32).pow(2)) as f32
        };
        assert!(d(t, b) > 90.0f32.powi(2), "trigger {t:?} and bumper {b:?} read alike");
    }

    #[test]
    fn xray_colours_read_the_param_map_by_group_key() {
        let mut map = serde_json::Map::new();
        map.insert("trigger".into(), serde_json::json!([0, 255, 0]));
        map.insert("bumper".into(), serde_json::json!([255, 0, 0, 255]));
        map.insert("not_a_group".into(), serde_json::json!([1, 2, 3]));
        let c = xray_colors_from_map(&map);
        assert_eq!(c.get(MaterialGroup::Trigger as usize), Some([0.0, 1.0, 0.0]));
        assert_eq!(c.get(MaterialGroup::Bumper as usize), Some([1.0, 0.0, 0.0]));
        assert_eq!(c.get(MaterialGroup::FaceA as usize), None);
    }

    /// A preset is an `xray_colors` map, so the renderer and the editor both read
    /// it by group key — and a preset that set a shell would be a colour that can
    /// never do anything (the shells are not inputs).
    #[test]
    fn the_face_colour_presets_colour_only_the_four_faces() {
        for p in FACE_COLOUR_PRESETS {
            let m = p.colours();
            assert_eq!(m.len(), 4, "{} sets more than the faces", p.key);
            for g in MaterialGroup::INPUT_GROUPS {
                let is_face = matches!(
                    g,
                    MaterialGroup::FaceA | MaterialGroup::FaceB | MaterialGroup::FaceX | MaterialGroup::FaceY
                );
                assert_eq!(
                    m.contains_key(g.key()),
                    is_face,
                    "{}: {g:?} should be {} in the preset",
                    p.key,
                    if is_face { "set" } else { "left to the class hue" }
                );
            }
        }
        assert_eq!(face_colour_preset("xbox").map(|p| p.key), Some("xbox"));
        assert_eq!(face_colour_preset("not-a-preset"), None);
    }

    /// The three presets only earn their keep if they disagree about A (that is
    /// what the three consoles do) and if their four colours read apart from each
    /// other — four ghosts of one colour over the overlapping diamond of face
    /// buttons is exactly the blob the effect exists to avoid.
    #[test]
    fn the_face_colour_presets_are_three_different_conventions() {
        let dominant = |c: [u8; 3]| match c[0].max(c[1]).max(c[2]) {
            v if v == c[0] => "r",
            v if v == c[1] => "g",
            _ => "b",
        };
        let by = |key: &str| face_colour_preset(key).expect("a shipped preset").faces;
        assert_eq!(dominant(by("xbox")[0]), "g", "Xbox A is green");
        assert_eq!(dominant(by("ds4")[0]), "b", "a Cross is blue");
        assert_eq!(dominant(by("nintendo")[0]), "r", "an SNES A is red");

        let spread = |c: [u8; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        for p in FACE_COLOUR_PRESETS {
            for (i, c) in p.faces.into_iter().enumerate() {
                assert!(spread(c) > 40, "{}: face {i} is a grey — it carries no hue cue", p.key);
                for (j, d) in p.faces.into_iter().enumerate() {
                    if i == j {
                        continue;
                    }
                    let d2 = (c[0] as i32 - d[0] as i32).pow(2)
                        + (c[1] as i32 - d[1] as i32).pow(2)
                        + (c[2] as i32 - d[2] as i32).pow(2);
                    assert!(d2 > 60i32.pow(2), "{}: faces {i} and {j} read alike: {c:?} {d:?}", p.key);
                }
            }
        }
    }

    #[test]
    fn schemes_are_full_length() {
        assert_eq!(builtin_scheme("DualSense").len(), N_GROUPS);
        assert_eq!(builtin_scheme("unknown-model").len(), N_GROUPS);
    }

    #[test]
    fn non_dualsense_secondary_shell_matches_main() {
        for m in ["Switch Pro", "Xbox One", "Gamecube", "unknown"] {
            let s = builtin_scheme(m);
            assert_eq!(
                s[MaterialGroup::ShellMain as usize],
                s[MaterialGroup::ShellSecondary as usize],
                "{m}: secondary shell should match main by default"
            );
        }
        let ds = builtin_scheme("DualSense");
        assert_ne!(
            ds[MaterialGroup::ShellMain as usize],
            ds[MaterialGroup::ShellSecondary as usize]
        );
    }

    /// Regenerate the editable `colors.fxcol` seed file in every model folder
    /// from the built-in palettes. Run manually after tweaking a palette:
    /// `cargo test -p flexinput-ui dump_default_fxcol -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn dump_default_fxcol_files() {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../app/assets/models");
        for entry in std::fs::read_dir(&base).expect("read models dir").flatten() {
            let dir = entry.path();
            if !dir.join("info.txt").is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let scheme = builtin_scheme(&name);
            let mut map = serde_json::Map::new();
            for (_, groups) in ROWS {
                for &g in *groups {
                    let c = scheme[g as usize];
                    map.insert(g.key().to_string(), serde_json::json!([c[0], c[1], c[2]]));
                }
            }
            let json = serde_json::to_string_pretty(&serde_json::Value::Object(map)).unwrap();
            let path = dir.join(DEFAULT_SCHEME_FILE);
            std::fs::write(&path, json).unwrap();
            println!("wrote {}", path.display());
        }
    }
}
