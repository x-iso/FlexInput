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

/// Drop all cached per-model default schemes (e.g. when the user models
/// directory changes and a same-named model may now shadow a bundled one).
pub fn clear_scheme_cache() {
    if let Ok(mut c) = scheme_cache().lock() {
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
