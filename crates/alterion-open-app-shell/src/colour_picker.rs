//! Colour palettes and the More Colors dialog, Office style.
//!
//! Nothing here knows about documents. A caller hands in the ten theme
//! colours it has, says which rows the palette shows, and gets back what was
//! picked as a [`Choice`]; turning that into a run property, a cell fill or a
//! shape outline is the caller's business. That is so the same control can
//! move to the shared application shell and serve Open Sheets and Open Deck
//! unchanged. It leans only on the shell's own pieces: `theme` colours,
//! `floating` layers, `controls::{TextInput, Button, Tooltip}` and
//! `icons::icon`.
//!
//! # Using it
//!
//! ```text
//! // A ribbon split button: the face applies the last colour used, the
//! // caret opens the palette.
//! ColourControl::split("font-colour", "font-color", "Font Color", Choice::Colour(Rgb::RED),
//!     Palette::colours(theme).automatic("Automatic", Rgb::BLACK).more_colours().current(now),
//!     move |choice, window, cx| apply(choice, window, cx))
//!     .remember_in(path_for_recent_colours)
//!     .render(cx)
//!
//! // A dialog field: a box showing the colour, opening the same palette.
//! ColourControl::dropdown("dialog-colour", palette, on_pick).render(cx)
//!
//! // Word's highlighter: a fixed set of fifteen, no theme, no dialog.
//! ColourControl::split("highlight", "highlight", "Text Highlight Color",
//!     Choice::Highlight(Highlight::Yellow), Palette::highlights().no_colour("No Color"), on_pick)
//! ```
//!
//! * [`Palette`] says what the drop-down shows: `colours(theme)` for the
//!   Office grid (theme colours with five tints or shades each, the ten
//!   Standard Colors, Recent Colors) or `highlights()` for Word's fifteen pens.
//!   `automatic(label, swatch)`, `no_colour(label)` and `more_colours()` add
//!   those rows; `current(choice)` outlines the swatch in use.
//! * [`ThemeColour`] is one slot of a theme, named by its DrawingML scheme
//!   name (`lt1`, `dk1`, `lt2`, `dk2`, `accent1` to `accent6`). [`theme`]
//!   builds the ten in palette order from whatever the document defines,
//!   falling back to the Office theme.
//! * [`Choice`] is what comes back: `Automatic`, `NoColour`, a `Theme` slot
//!   (with the tint or shade [`Step`] when it is not the base colour), a plain
//!   `Colour`, or a `Highlight` pen.
//! * The palette and the dialog float (`deferred`), so a ribbon or a dialog
//!   that clips its children does not clip them. One palette is open at a
//!   time across the application, as in Office; which one, the dialog, the
//!   last colour each button applied and the Recent Colors are kept in a gpui
//!   `Global` here, so a caller holds no state for any of it.
//! * Recent Colors are the colours chosen in the More Colors dialog, newest
//!   first, ten at most, as Office keeps them. `remember_in(path)` names the
//!   file they persist in (one `RRGGBB` per line); without it they last the
//!   session.
//!
//! The More Colors dialog has Office's two tabs. Standard is a grid of common
//! colours. Custom is a saturation and value square with a hue strip, both
//! painted on a canvas and draggable, plus red, green and blue fields, hue,
//! saturation and luminance fields on Office's 0 to 255 scale, a hex field,
//! and the new colour shown over the current one. There is no eyedropper:
//! gpui has no way to read a pixel from the screen.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyElement, App, BorderStyle, Bounds, Context, DispatchPhase, ElementId, Entity, FocusHandle, Focusable, Global, Hsla,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString,
    Subscription, Window, anchored, canvas, deferred, div, fill, linear_color_stop, linear_gradient, point,
    prelude::*, px, quad,
};

use crate::controls::{Button, TextInput, TextInputEvent, Tooltip};
use crate::theme::{ActiveTheme, Colours, metrics, text};

// ------------------------------------------------------------------ colour

/// A colour as the file formats store it: eight bits a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const BLACK: Rgb = Rgb::new(0x00, 0x00, 0x00);
    pub const RED: Rgb = Rgb::new(0xFF, 0x00, 0x00);

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    const fn from_u32(value: u32) -> Self {
        Self::new((value >> 16) as u8, (value >> 8) as u8, value as u8)
    }

    /// `RRGGBB`, `#RRGGBB`, or the three digit shorthand. Spaces around it
    /// are forgiven; anything else is not a colour.
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.trim().trim_start_matches('#');
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        match digits.len() {
            6 => u32::from_str_radix(digits, 16).ok().map(Self::from_u32),
            3 => {
                let doubled: String = digits.chars().flat_map(|c| [c, c]).collect();
                u32::from_str_radix(&doubled, 16).ok().map(Self::from_u32)
            }
            _ => None,
        }
    }

    /// `RRGGBB` in capitals, the way `.docx`, `.xlsx` and `.pptx` all write
    /// a colour.
    pub fn hex(self) -> String {
        format!("{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub fn hsla(self) -> Hsla {
        gpui::Rgba { r: self.r as f32 / 255.0, g: self.g as f32 / 255.0, b: self.b as f32 / 255.0, a: 1.0 }.into()
    }

    fn unit(self) -> [f64; 3] {
        [self.r, self.g, self.b].map(|v| v as f64 / 255.0)
    }

    /// Back from channels in 0 to 1. Halves round down, which is what
    /// Office's own palette arithmetic does: its "Black, Lighter 50%" is
    /// 7F7F7F, not 808080.
    fn from_unit([r, g, b]: [f64; 3]) -> Self {
        let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0 - 0.5).ceil().clamp(0.0, 255.0) as u8;
        Self::new(channel(r), channel(g), channel(b))
    }
}

/// Hue in degrees (0 to 360) of the largest and smallest channels, shared by
/// the HSV and HSL conversions.
fn hue_of([r, g, b]: [f64; 3]) -> f64 {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let delta = max - min;
    if delta <= 0.0 {
        return 0.0;
    }
    let sector = if max == r {
        ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    sector * 60.0
}

/// The channels of a colour of hue `h` (degrees), chroma `c`, with `m`
/// added to each, the last step of both HSV and HSL to RGB.
fn from_chroma(h: f64, c: f64, m: f64) -> [f64; 3] {
    let h = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m]
}

/// Hue (degrees), saturation and value (0 to 1): the picker's square and
/// strip.
pub fn rgb_to_hsv(rgb: Rgb) -> (f64, f64, f64) {
    let unit = rgb.unit();
    let max = unit.iter().cloned().fold(0.0, f64::max);
    let min = unit.iter().cloned().fold(1.0, f64::min);
    let saturation = if max > 0.0 { (max - min) / max } else { 0.0 };
    (hue_of(unit), saturation, max)
}

pub fn hsv_to_rgb(h: f64, s: f64, v: f64) -> Rgb {
    let (s, v) = (s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
    let c = v * s;
    Rgb::from_unit(from_chroma(h, c, v - c))
}

/// Hue (degrees), saturation and luminance (0 to 1): Office's colour model
/// for tints and shades, and the dialog's HSL fields.
pub fn rgb_to_hsl(rgb: Rgb) -> (f64, f64, f64) {
    let unit = rgb.unit();
    let max = unit.iter().cloned().fold(0.0, f64::max);
    let min = unit.iter().cloned().fold(1.0, f64::min);
    let l = (max + min) / 2.0;
    let delta = max - min;
    let s = if delta <= 0.0 { 0.0 } else { delta / (1.0 - (2.0 * l - 1.0).abs()) };
    (hue_of(unit), s.clamp(0.0, 1.0), l)
}

pub fn hsl_to_rgb(h: f64, s: f64, l: f64) -> Rgb {
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    Rgb::from_unit(from_chroma(h, c, l - c / 2.0))
}

/// What Office calls a colour in a tooltip: "Blue", "Dark Red", "Light
/// Gray". A name by hue and lightness, because a theme's colours are
/// whatever its author chose and Office names them the same way.
pub fn describe(rgb: Rgb) -> &'static str {
    let (h, s, l) = rgb_to_hsl(rgb);
    if l >= 0.97 {
        return "White";
    }
    if l <= 0.03 {
        return "Black";
    }
    if s < 0.12 {
        return if l > 0.75 {
            "Light Gray"
        } else if l < 0.3 {
            "Dark Gray"
        } else {
            "Gray"
        };
    }
    let dark = l < 0.28;
    let light = l > 0.75;
    match h {
        h if !(15.0..345.0).contains(&h) => {
            if dark {
                "Dark Red"
            } else if light {
                "Rose"
            } else {
                "Red"
            }
        }
        h if h < 40.0 => {
            if dark {
                "Brown"
            } else if light {
                "Tan"
            } else {
                "Orange"
            }
        }
        h if h < 52.0 => "Gold",
        h if h < 68.0 => "Yellow",
        h if h < 100.0 => "Light Green",
        h if h < 150.0 => {
            if dark {
                "Dark Green"
            } else if light {
                "Light Green"
            } else {
                "Green"
            }
        }
        h if h < 185.0 => {
            if light {
                "Turquoise"
            } else {
                "Teal"
            }
        }
        h if h < 250.0 => {
            if dark {
                "Dark Blue"
            } else if light {
                "Light Blue"
            } else {
                "Blue"
            }
        }
        h if h < 290.0 => {
            if light {
                "Lavender"
            } else {
                "Purple"
            }
        }
        _ => {
            if dark {
                "Plum"
            } else {
                "Pink"
            }
        }
    }
}

// ------------------------------------------------------------------- theme

/// A tint or shade of a theme colour, as Office's palette builds them:
/// `lumMod` and `lumOff` in percent on the colour's HSL luminance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub lum_mod: u32,
    pub lum_off: u32,
}

impl Step {
    const fn lighter(by: u32) -> Self {
        Self { lum_mod: 100 - by, lum_off: by }
    }

    const fn darker(by: u32) -> Self {
        Self { lum_mod: 100 - by, lum_off: 0 }
    }

    /// "Lighter 40%", "Darker 25%", as the tooltip says it.
    pub fn label(self) -> String {
        if self.lum_off > 0 {
            format!("Lighter {}%", self.lum_off)
        } else {
            format!("Darker {}%", 100 - self.lum_mod)
        }
    }

    pub fn apply(self, rgb: Rgb) -> Rgb {
        let (h, s, l) = rgb_to_hsl(rgb);
        let l = l * self.lum_mod as f64 / 100.0 + self.lum_off as f64 / 100.0;
        hsl_to_rgb(h, s, l)
    }
}

/// The five rows under a theme colour, top to bottom. Office picks the set
/// by the colour's luminance: white only gets darker, black only lighter, a
/// very light or very dark colour gets wider steps so the column is not five
/// near copies of itself, and everything else gets lighter by 80, 60 and 40
/// percent and darker by 25 and 50.
pub fn steps(rgb: Rgb) -> [Step; 5] {
    let (_, _, l) = rgb_to_hsl(rgb);
    if l >= 1.0 {
        [5, 15, 25, 35, 50].map(Step::darker)
    } else if l <= 0.0 {
        [50, 35, 25, 15, 5].map(Step::lighter)
    } else if l < 0.2 {
        [90, 75, 50, 25, 10].map(Step::lighter)
    } else if l > 0.8 {
        [10, 25, 50, 75, 90].map(Step::darker)
    } else {
        [Step::lighter(80), Step::lighter(60), Step::lighter(40), Step::darker(25), Step::darker(50)]
    }
}

/// One slot of a theme.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeColour {
    /// The DrawingML scheme name: `lt1`, `dk1`, `lt2`, `dk2`, `accent1` to
    /// `accent6`. Each format spells its own reference to it (Word's
    /// `w:themeColor="text1"`, Excel's theme index); the caller translates.
    pub slot: SharedString,
    /// What Office calls the slot: "Background 1", "Accent 3".
    pub name: SharedString,
    pub rgb: Rgb,
}

/// The Office theme (2023 onwards) in palette order: scheme name, Office's
/// name for the slot, colour.
const OFFICE_THEME: [(&str, &str, u32); 10] = [
    ("lt1", "Background 1", 0xFFFFFF),
    ("dk1", "Text 1", 0x000000),
    ("lt2", "Background 2", 0xE8E8E8),
    ("dk2", "Text 2", 0x0E2841),
    ("accent1", "Accent 1", 0x156082),
    ("accent2", "Accent 2", 0xE97132),
    ("accent3", "Accent 3", 0x196B24),
    ("accent4", "Accent 4", 0x0F9ED5),
    ("accent5", "Accent 5", 0xA02B93),
    ("accent6", "Accent 6", 0x4EA72E),
];

/// The ten theme colours in palette order, each from `defined` (a lookup by
/// scheme name into the document's theme) where it has one and the Office
/// theme's where it does not.
pub fn theme(defined: impl Fn(&str) -> Option<Rgb>) -> Vec<ThemeColour> {
    OFFICE_THEME
        .iter()
        .map(|(slot, name, fallback)| ThemeColour {
            slot: SharedString::new_static(slot),
            name: SharedString::new_static(name),
            rgb: defined(slot).unwrap_or(Rgb::from_u32(*fallback)),
        })
        .collect()
}

/// Office's ten Standard Colors.
pub const STANDARD: [(&str, Rgb); 10] = [
    ("Dark Red", Rgb::from_u32(0xC00000)),
    ("Red", Rgb::from_u32(0xFF0000)),
    ("Orange", Rgb::from_u32(0xFFC000)),
    ("Yellow", Rgb::from_u32(0xFFFF00)),
    ("Light Green", Rgb::from_u32(0x92D050)),
    ("Green", Rgb::from_u32(0x00B050)),
    ("Light Blue", Rgb::from_u32(0x00B0F0)),
    ("Blue", Rgb::from_u32(0x0070C0)),
    ("Dark Blue", Rgb::from_u32(0x002060)),
    ("Purple", Rgb::from_u32(0x7030A0)),
];

// --------------------------------------------------------------- highlight

/// Word's highlighter pens. `w:highlight` is a fixed list of names, not a
/// colour, so the pen is an enum and only these can be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Highlight {
    Yellow,
    BrightGreen,
    Turquoise,
    Pink,
    Blue,
    Red,
    DarkBlue,
    Teal,
    Green,
    Violet,
    DarkRed,
    DarkYellow,
    Gray50,
    Gray25,
    Black,
}

impl Highlight {
    /// In the order Word's grid shows them, five to a row.
    pub const ALL: [Highlight; 15] = [
        Highlight::Yellow,
        Highlight::BrightGreen,
        Highlight::Turquoise,
        Highlight::Pink,
        Highlight::Blue,
        Highlight::Red,
        Highlight::DarkBlue,
        Highlight::Teal,
        Highlight::Green,
        Highlight::Violet,
        Highlight::DarkRed,
        Highlight::DarkYellow,
        Highlight::Gray50,
        Highlight::Gray25,
        Highlight::Black,
    ];

    /// The `ST_HighlightColor` value.
    pub fn ooxml(self) -> &'static str {
        match self {
            Highlight::Yellow => "yellow",
            Highlight::BrightGreen => "green",
            Highlight::Turquoise => "cyan",
            Highlight::Pink => "magenta",
            Highlight::Blue => "blue",
            Highlight::Red => "red",
            Highlight::DarkBlue => "darkBlue",
            Highlight::Teal => "darkCyan",
            Highlight::Green => "darkGreen",
            Highlight::Violet => "darkMagenta",
            Highlight::DarkRed => "darkRed",
            Highlight::DarkYellow => "darkYellow",
            Highlight::Gray50 => "darkGray",
            Highlight::Gray25 => "lightGray",
            Highlight::Black => "black",
        }
    }

    /// The pen a stored value names. Case is forgiven because some writers
    /// are careless with it; `white` and `none` are legal values with no pen
    /// in Word's grid, so they are not one of these.
    pub fn from_ooxml(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|pen| pen.ooxml().eq_ignore_ascii_case(value))
    }

    pub fn name(self) -> &'static str {
        match self {
            Highlight::Yellow => "Yellow",
            Highlight::BrightGreen => "Bright Green",
            Highlight::Turquoise => "Turquoise",
            Highlight::Pink => "Pink",
            Highlight::Blue => "Blue",
            Highlight::Red => "Red",
            Highlight::DarkBlue => "Dark Blue",
            Highlight::Teal => "Teal",
            Highlight::Green => "Green",
            Highlight::Violet => "Violet",
            Highlight::DarkRed => "Dark Red",
            Highlight::DarkYellow => "Dark Yellow",
            Highlight::Gray50 => "Gray-50%",
            Highlight::Gray25 => "Gray-25%",
            Highlight::Black => "Black",
        }
    }

    pub fn rgb(self) -> Rgb {
        Rgb::from_u32(match self {
            Highlight::Yellow => 0xFFFF00,
            Highlight::BrightGreen => 0x00FF00,
            Highlight::Turquoise => 0x00FFFF,
            Highlight::Pink => 0xFF00FF,
            Highlight::Blue => 0x0000FF,
            Highlight::Red => 0xFF0000,
            Highlight::DarkBlue => 0x000080,
            Highlight::Teal => 0x008080,
            Highlight::Green => 0x008000,
            Highlight::Violet => 0x800080,
            Highlight::DarkRed => 0x800000,
            Highlight::DarkYellow => 0x808000,
            Highlight::Gray50 => 0x808080,
            Highlight::Gray25 => 0xC0C0C0,
            Highlight::Black => 0x000000,
        })
    }
}

// ------------------------------------------------------------------ choice

/// What was picked.
#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    /// The Automatic row: whatever the format means by no explicit colour
    /// (Word writes `auto`).
    Automatic,
    /// The No Color row.
    NoColour,
    /// A theme colour. `step` is the tint or shade row, `None` for the base
    /// colour; `rgb` is the colour either way, for formats or fields that
    /// can only hold a value.
    Theme { slot: SharedString, step: Option<Step>, rgb: Rgb },
    /// A colour by value: a Standard Color, a Recent Color, or one from the
    /// dialog.
    Colour(Rgb),
    Highlight(Highlight),
}

impl Choice {
    /// The colour this stands for, where it is one.
    pub fn rgb(&self) -> Option<Rgb> {
        match self {
            Choice::Theme { rgb, .. } | Choice::Colour(rgb) => Some(*rgb),
            Choice::Highlight(pen) => Some(pen.rgb()),
            Choice::Automatic | Choice::NoColour => None,
        }
    }

    /// Whether a swatch showing `swatch` is the one in use. A theme slot
    /// matches its own swatch only, so a run in Accent 1 outlines Accent 1
    /// and not a Standard Color that happens to share its value; a plain
    /// colour matches any swatch of that value.
    fn shows(&self, swatch: &Choice) -> bool {
        match (self, swatch) {
            (Choice::Theme { slot: a, step: x, .. }, Choice::Theme { slot: b, step: y, .. }) => a == b && x == y,
            (Choice::Theme { .. }, _) => false,
            (Choice::Colour(a), other) => other.rgb() == Some(*a),
            (a, b) => a == b,
        }
    }
}

// ----------------------------------------------------------------- palette

/// What a palette drop-down shows.
#[derive(Clone)]
pub struct Palette {
    /// `None` for the highlighter's fixed pens.
    theme: Option<Vec<ThemeColour>>,
    automatic: Option<(SharedString, Rgb)>,
    no_colour: Option<SharedString>,
    more: bool,
    current: Option<Choice>,
}

impl Palette {
    /// The Office colour grid: theme colours with their tints and shades,
    /// then the Standard Colors.
    pub fn colours(theme: Vec<ThemeColour>) -> Self {
        Self { theme: Some(theme), automatic: None, no_colour: None, more: false, current: None }
    }

    /// Word's fifteen highlighter pens.
    pub fn highlights() -> Self {
        Self { theme: None, automatic: None, no_colour: None, more: false, current: None }
    }

    /// An Automatic row at the top, with the colour it stands for.
    pub fn automatic(mut self, label: impl Into<SharedString>, swatch: Rgb) -> Self {
        self.automatic = Some((label.into(), swatch));
        self
    }

    /// A No Color row.
    pub fn no_colour(mut self, label: impl Into<SharedString>) -> Self {
        self.no_colour = Some(label.into());
        self
    }

    /// More Colors... and, with it, Recent Colors.
    pub fn more_colours(mut self) -> Self {
        self.more = true;
        self
    }

    /// The colour in use, outlined.
    pub fn current(mut self, current: Option<Choice>) -> Self {
        self.current = current;
        self
    }

    fn is_current(&self, swatch: &Choice) -> bool {
        self.current.as_ref().is_some_and(|current| current.shows(swatch))
    }

    /// The colour a face shows for `choice`: Automatic is its swatch, No
    /// Color is nothing.
    fn shown(&self, choice: &Choice) -> Option<Rgb> {
        match choice {
            Choice::Automatic => self.automatic.as_ref().map(|(_, rgb)| *rgb),
            other => other.rgb(),
        }
    }

    /// What a drop-down box says it holds.
    fn caption(&self, choice: &Choice) -> SharedString {
        match choice {
            Choice::Automatic => self.automatic.as_ref().map(|(label, _)| label.clone()).unwrap_or_else(|| "Automatic".into()),
            Choice::NoColour => self.no_colour.clone().unwrap_or_else(|| "No Color".into()),
            Choice::Highlight(pen) => pen.name().into(),
            Choice::Theme { slot, step, rgb } => {
                let name = self
                    .theme
                    .iter()
                    .flatten()
                    .find(|colour| colour.slot == *slot)
                    .map(|colour| colour.name.clone())
                    .unwrap_or_else(|| slot.clone());
                match step {
                    Some(step) => format!("{name}, {}", step.label()).into(),
                    None => format!("{}, {name}", describe(*rgb)).into(),
                }
            }
            Choice::Colour(rgb) => STANDARD
                .iter()
                .find(|(_, standard)| standard == rgb)
                .map(|(name, _)| SharedString::new_static(name))
                .unwrap_or_else(|| format!("#{}", rgb.hex()).into()),
        }
    }
}

const SWATCH: f32 = 15.0;
/// How many Recent Colors are kept, a row's worth.
const RECENT: usize = 10;

type Pick = Rc<dyn Fn(&Choice, &mut Window, &mut App)>;
type Action = Rc<dyn Fn(&mut Window, &mut App)>;
/// What the More Colors dialog does with the colour on OK.
type Confirm = Rc<dyn Fn(Rgb, &mut Window, &mut App)>;

/// One square of colour. The ring around it lights on hover and stays lit
/// on the colour in use.
fn swatch(id: impl Into<ElementId>, rgb: Rgb, tip: SharedString, selected: bool, on: Action, c: Colours) -> AnyElement {
    div()
        .id(id)
        .flex_none()
        .size(px(SWATCH + 4.0))
        .p(px(1.0))
        .border_1()
        .rounded(px(2.0))
        .border_color(if selected { c.accent } else { gpui::transparent_black() })
        .when(selected, |s| s.bg(c.accent_dim))
        .hover(move |s| s.border_color(c.accent))
        .cursor_pointer()
        .tooltip(Tooltip::text(tip))
        .on_click(move |_, window, cx| on(window, cx))
        .child(div().size_full().bg(rgb.hsla()).border_1().border_color(c.line_soft))
        .into_any_element()
}

/// A full width row of the palette: Automatic, No Color, More Colors.
fn palette_row(id: &'static str, lead: AnyElement, label: SharedString, selected: bool, on: Action, c: Colours) -> AnyElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.0))
        .h(px(24.0))
        .px(px(4.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(if selected { c.accent } else { gpui::transparent_black() })
        .when(selected, |s| s.bg(c.accent_dim))
        .text_size(px(text::BODY))
        .text_color(c.ink)
        .cursor_pointer()
        .hover(move |s| s.bg(c.hover))
        .on_click(move |_, window, cx| on(window, cx))
        .child(div().w(px(SWATCH + 4.0)).flex_none().flex().justify_center().child(lead))
        .child(div().whitespace_nowrap().child(label))
        .into_any_element()
}

fn heading(label: &'static str, c: Colours) -> AnyElement {
    div()
        .pt(px(6.0))
        .pb(px(2.0))
        .px(px(2.0))
        .text_size(px(text::SMALL))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(c.ink_soft)
        .child(label)
        .into_any_element()
}

/// The palette's contents.
fn palette_body(palette: &Palette, recent: &[Rgb], pick: Pick, more: Option<Action>, cx: &App) -> AnyElement {
    let c = *cx.colours();
    let choose = |choice: Choice| -> Action {
        let pick = pick.clone();
        Rc::new(move |window, cx| pick(&choice, window, cx))
    };
    let mut body = div().p(px(6.0)).flex().flex_col().gap(px(1.0));

    if let Some((label, rgb)) = &palette.automatic {
        let lead = div().size(px(SWATCH)).bg(rgb.hsla()).border_1().border_color(c.line_soft).into_any_element();
        body = body.child(palette_row(
            "palette-automatic",
            lead,
            label.clone(),
            palette.is_current(&Choice::Automatic),
            choose(Choice::Automatic),
            c,
        ));
    }

    match &palette.theme {
        Some(theme) => {
            body = body.child(heading("Theme Colors", c));
            let columns = theme.iter().enumerate().map(|(column, colour)| {
                let base = Choice::Theme { slot: colour.slot.clone(), step: None, rgb: colour.rgb };
                let family = describe(colour.rgb);
                let top = swatch(
                    ("palette-theme", column),
                    colour.rgb,
                    format!("{family}, {}", colour.name).into(),
                    palette.is_current(&base),
                    choose(base),
                    c,
                );
                let shades = steps(colour.rgb).into_iter().enumerate().map(|(row, step)| {
                    let rgb = step.apply(colour.rgb);
                    let choice = Choice::Theme { slot: colour.slot.clone(), step: Some(step), rgb };
                    swatch(
                        ("palette-shade", column * 5 + row),
                        rgb,
                        format!("{family}, {}, {}", colour.name, step.label()).into(),
                        palette.is_current(&choice),
                        choose(choice),
                        c,
                    )
                });
                // The base colour stands apart from its column of shades, as
                // Office draws it.
                div()
                    .flex()
                    .flex_col()
                    .child(div().mb(px(4.0)).child(top))
                    .children(shades)
            });
            body = body.child(div().flex().gap(px(1.0)).children(columns));

            body = body.child(heading("Standard Colors", c));
            let standard = STANDARD.iter().enumerate().map(|(index, (name, rgb))| {
                let choice = Choice::Colour(*rgb);
                swatch(("palette-standard", index), *rgb, SharedString::new_static(name), palette.is_current(&choice), choose(choice), c)
            });
            body = body.child(div().flex().gap(px(1.0)).children(standard));

            if palette.more && !recent.is_empty() {
                body = body.child(heading("Recent Colors", c));
                let recent = recent.iter().enumerate().map(|(index, rgb)| {
                    let choice = Choice::Colour(*rgb);
                    let tip = format!("RGB({}, {}, {})", rgb.r, rgb.g, rgb.b).into();
                    swatch(("palette-recent", index), *rgb, tip, palette.is_current(&choice), choose(choice), c)
                });
                body = body.child(div().flex().gap(px(1.0)).children(recent));
            }
        }
        None => {
            let pens = Highlight::ALL.chunks(5).enumerate().map(|(row, pens)| {
                div().flex().gap(px(1.0)).children(pens.iter().enumerate().map(|(column, pen)| {
                    let choice = Choice::Highlight(*pen);
                    swatch(
                        ("palette-pen", row * 5 + column),
                        pen.rgb(),
                        SharedString::new_static(pen.name()),
                        palette.is_current(&choice),
                        choose(choice),
                        c,
                    )
                }))
            });
            body = body.child(div().flex().flex_col().gap(px(1.0)).children(pens));
        }
    }

    if palette.no_colour.is_some() || more.is_some() {
        body = body.child(div().my(px(4.0)).h(px(1.0)).bg(c.line_soft));
    }
    if let Some(label) = &palette.no_colour {
        let lead = crate::icons::icon("no-colour", 14.0, cx).text_color(c.ink_soft).into_any_element();
        body = body.child(palette_row(
            "palette-none",
            lead,
            label.clone(),
            palette.is_current(&Choice::NoColour),
            choose(Choice::NoColour),
            c,
        ));
    }
    if let Some(more) = more {
        let lead = crate::icons::icon("palette", 14.0, cx).text_color(c.ink_soft).into_any_element();
        body = body.child(palette_row("palette-more", lead, "More Colors...".into(), false, more, c));
    }
    body.into_any_element()
}

// ------------------------------------------------------------ shared state

/// Which palette is open, the More Colors dialog, each control's last
/// colour and the Recent Colors, for the whole application. One palette at
/// a time, as in Office: opening one closes any other.
#[derive(Default)]
struct Popups {
    open: Option<SharedString>,
    dialog: Option<(SharedString, Entity<ColourDialog>)>,
    /// `None` until first read from the file.
    recent: Option<Vec<Rgb>>,
    last: HashMap<SharedString, Choice>,
}

impl Global for Popups {}

fn load_recent(store: Option<&Path>) -> Vec<Rgb> {
    store
        .and_then(|path| alterion_fs::read_to_string(path).ok())
        .map(|text| text.lines().filter_map(Rgb::parse).take(RECENT).collect())
        .unwrap_or_default()
}

/// Add a colour to the front of Recent Colors and write the list out.
/// Quiet on failure: a colour not remembered is not worth an error.
fn remember(rgb: Rgb, store: Option<&Path>, cx: &mut App) {
    let popups = cx.default_global::<Popups>();
    let recent = popups.recent.get_or_insert_with(|| load_recent(store));
    recent.retain(|known| *known != rgb);
    recent.insert(0, rgb);
    recent.truncate(RECENT);
    if let Some(path) = store {
        let text: String = recent.iter().map(|rgb| format!("{}\n", rgb.hex())).collect();
        if let Some(parent) = path.parent() {
            let _ = alterion_fs::create_dir_all(parent);
        }
        let _ = alterion_fs::write(path, text);
    }
}

/// Open the palette keyed `key`, closing any other. For a caller that opens
/// a control's palette from somewhere other than its own button (a menu row,
/// say); the control itself must still be rendered, with
/// [`ColourControl::hidden`] if it has no button of its own, and the palette
/// drops from wherever it is laid out.
pub fn open_palette(key: impl Into<SharedString>, store: Option<&Path>, cx: &mut App) {
    let popups = cx.default_global::<Popups>();
    if popups.recent.is_none() {
        popups.recent = Some(load_recent(store));
    }
    popups.open = Some(key.into());
    cx.refresh_windows();
}

fn close_palette(cx: &mut App) {
    cx.default_global::<Popups>().open = None;
    cx.refresh_windows();
}

fn close_dialog(cx: &mut App) {
    cx.default_global::<Popups>().dialog = None;
    cx.refresh_windows();
}

// ----------------------------------------------------------------- control

enum Look {
    /// A ribbon split button: a glyph with a bar of the colour it applies.
    Split { glyph: &'static str, tip: SharedString, first: Choice },
    /// A box showing the colour, for a dialog field.
    Dropdown,
    /// No face; the palette is opened with [`open_palette`].
    Hidden,
}

/// A colour control: its face, its palette and its More Colors dialog.
pub struct ColourControl {
    key: SharedString,
    look: Look,
    palette: Palette,
    store: Option<PathBuf>,
    on_pick: Pick,
}

impl ColourControl {
    /// A split button. The face applies the last colour this button applied,
    /// `first` until there is one, and shows it in the bar under the glyph;
    /// the caret opens the palette.
    pub fn split(
        key: impl Into<SharedString>,
        glyph: &'static str,
        tip: impl Into<SharedString>,
        first: Choice,
        palette: Palette,
        on_pick: impl Fn(&Choice, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self::new(key, Look::Split { glyph, tip: tip.into(), first }, palette, on_pick)
    }

    /// A drop-down box showing the palette's current colour.
    pub fn dropdown(
        key: impl Into<SharedString>,
        palette: Palette,
        on_pick: impl Fn(&Choice, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self::new(key, Look::Dropdown, palette, on_pick)
    }

    /// No face of its own: the palette and dialog only, opened by
    /// [`open_palette`] with the same key.
    pub fn hidden(
        key: impl Into<SharedString>,
        palette: Palette,
        on_pick: impl Fn(&Choice, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self::new(key, Look::Hidden, palette, on_pick)
    }

    fn new(
        key: impl Into<SharedString>,
        look: Look,
        palette: Palette,
        on_pick: impl Fn(&Choice, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { key: key.into(), look, palette, store: None, on_pick: Rc::new(on_pick) }
    }

    /// The file Recent Colors persist in.
    pub fn remember_in(mut self, store: Option<PathBuf>) -> Self {
        self.store = store;
        self
    }

    pub fn render(self, cx: &App) -> AnyElement {
        let c = *cx.colours();
        let popups = cx.try_global::<Popups>();
        let was_open = popups.and_then(|p| p.open.as_ref()).is_some_and(|key| *key == self.key);
        let dialog =
            popups.and_then(|p| p.dialog.as_ref()).filter(|(key, _)| *key == self.key).map(|(_, dialog)| dialog.clone());
        let last = popups.and_then(|p| p.last.get(&self.key).cloned());
        let recent = popups.and_then(|p| p.recent.clone()).unwrap_or_default();
        let store: Option<Rc<Path>> = self.store.as_deref().map(Rc::from);

        // Every pick goes through here: the palette closes, the control
        // remembers it for its face, then the caller hears of it.
        let pick: Pick = {
            let (key, on_pick) = (self.key.clone(), self.on_pick.clone());
            Rc::new(move |choice: &Choice, window: &mut Window, cx: &mut App| {
                let popups = cx.default_global::<Popups>();
                popups.open = None;
                popups.last.insert(key.clone(), choice.clone());
                cx.refresh_windows();
                on_pick(choice, window, cx);
            })
        };

        // Clicking the face while the palette is open closes it. The click
        // outside the palette has already closed it by then, so what decides
        // is whether it was open when this frame was drawn.
        let toggle = {
            let (key, store) = (self.key.clone(), store.clone());
            move |_: &MouseDownEvent, _: &mut Window, cx: &mut App| {
                if was_open {
                    close_palette(cx);
                } else {
                    open_palette(key.clone(), store.as_deref(), cx);
                }
                cx.stop_propagation();
            }
        };

        let face = match &self.look {
            Look::Split { glyph, tip, first } => {
                let apply = last.clone().unwrap_or_else(|| first.clone());
                let bar = self.palette.shown(&apply);
                let main = {
                    let pick = pick.clone();
                    div()
                        .id(ElementId::from((self.key.clone(), 0)))
                        .w(px(22.0))
                        .h_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(1.0))
                        .rounded_l(px(3.0))
                        .hover(move |s| s.bg(c.hover))
                        .active(move |s| s.bg(c.pressed))
                        .tooltip(Tooltip::text(tip.clone()))
                        .on_click(move |_, window, cx| pick(&apply, window, cx))
                        .child(crate::icons::icon(glyph, 15.0, cx).text_color(c.ink))
                        .child(
                            div()
                                .w(px(15.0))
                                .h(px(4.0))
                                .border_1()
                                .border_color(c.line)
                                .when_some(bar, |b, rgb| b.bg(rgb.hsla())),
                        )
                };
                let caret = div()
                    .id(ElementId::from((self.key.clone(), 1)))
                    .w(px(12.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_r(px(3.0))
                    .hover(move |s| s.bg(c.hover))
                    .when(was_open, |s| s.bg(c.accent_dim))
                    .tooltip(Tooltip::text(format!("{tip} options")))
                    .on_mouse_down(MouseButton::Left, toggle)
                    .child(crate::icons::icon("caret-down", 12.0, cx).text_color(c.ink_soft).opacity(0.65));
                Some(
                    div()
                        .flex()
                        .flex_none()
                        .h(px(21.0))
                        .border_1()
                        .rounded(px(3.0))
                        .border_color(if was_open { c.accent_line } else { gpui::transparent_black() })
                        .hover(move |s| s.border_color(c.line))
                        .child(main)
                        .child(caret)
                        .into_any_element(),
                )
            }
            Look::Dropdown => {
                let now = self.palette.current.clone().unwrap_or(Choice::Automatic);
                let shown = self.palette.shown(&now);
                Some(
                    div()
                        .id(ElementId::from(self.key.clone()))
                        .w_full()
                        .h(px(26.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(8.0))
                        .bg(c.surface_3)
                        .border_1()
                        .border_color(if was_open { c.accent } else { c.line })
                        .rounded(px(metrics::RADIUS))
                        .text_size(px(text::BODY))
                        .text_color(c.ink)
                        .cursor_pointer()
                        .hover(move |s| s.bg(c.surface_4))
                        .on_mouse_down(MouseButton::Left, toggle)
                        .child(
                            div()
                                .w(px(28.0))
                                .h(px(14.0))
                                .flex_none()
                                .border_1()
                                .border_color(c.line)
                                .when_some(shown, |b, rgb| b.bg(rgb.hsla())),
                        )
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(self.palette.caption(&now)))
                        .child(crate::icons::icon("caret-down", 12.0, cx).text_color(c.ink_soft))
                        .into_any_element(),
                )
            }
            Look::Hidden => None,
        };

        let more: Option<Action> = self.palette.more.then(|| {
            let (key, pick, store) = (self.key.clone(), pick.clone(), store.clone());
            let start = self.palette.current.as_ref().and_then(|now| self.palette.shown(now)).unwrap_or(Rgb::BLACK);
            Rc::new(move |window: &mut Window, cx: &mut App| {
                close_palette(cx);
                let (pick, store) = (pick.clone(), store.clone());
                let on_ok = move |rgb: Rgb, window: &mut Window, cx: &mut App| {
                    remember(rgb, store.as_deref(), cx);
                    pick(&Choice::Colour(rgb), window, cx);
                };
                let dialog = cx.new(|cx| ColourDialog::new(start, Rc::new(on_ok), window, cx));
                cx.default_global::<Popups>().dialog = Some((key.clone(), dialog));
                cx.refresh_windows();
            }) as Action
        });

        let palette = was_open.then(|| {
            let body = palette_body(&self.palette, &recent, pick.clone(), more, cx);
            crate::floating::popover_below(body, |_, cx| close_palette(cx), cx)
        });

        // Relative, because the palette drops from this box's bottom edge.
        div()
            .relative()
            .flex_none()
            .when(matches!(self.look, Look::Dropdown), |d| d.w_full())
            // With no face, the box takes the size of whatever it is laid
            // over, so the palette drops from that thing's bottom edge.
            .when(matches!(self.look, Look::Hidden), |d| d.size_full())
            .children(face)
            .children(palette)
            .children(dialog.map(|dialog| dialog.into_any_element()))
            .into_any_element()
    }
}

// ------------------------------------------------------------------ dialog

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Standard,
    Custom,
}

/// Which part of the Custom tab the pointer is dragging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drag {
    Square,
    Strip,
}

/// Which group of fields a change came from, so the others follow it and
/// it is left as typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fields {
    Hex,
    Rgb,
    Hsl,
}

const SQUARE: f32 = 196.0;
const STRIP_W: f32 = 18.0;

/// Office's More Colors dialog.
///
/// The colour is held as hue, saturation and value rather than as RGB, so
/// the hue survives dragging through grey or black: at zero saturation every
/// hue is the same colour, and the strip should not jump back to red.
struct ColourDialog {
    focus: FocusHandle,
    /// What had the keyboard before the dialog opened, to give it back.
    previous: Option<FocusHandle>,
    tab: Tab,
    hue: f64,
    sat: f64,
    val: f64,
    current: Rgb,
    hex: Entity<TextInput>,
    red: Entity<TextInput>,
    green: Entity<TextInput>,
    blue: Entity<TextInput>,
    h: Entity<TextInput>,
    s: Entity<TextInput>,
    l: Entity<TextInput>,
    square: Rc<Cell<Bounds<Pixels>>>,
    strip: Rc<Cell<Bounds<Pixels>>>,
    dragging: Option<Drag>,
    on_ok: Confirm,
    _subscriptions: Vec<Subscription>,
}

impl ColourDialog {
    fn new(current: Rgb, on_ok: Confirm, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |cx: &mut Context<Self>| cx.new(|cx| TextInput::new("", cx));
        let (hex, red, green, blue, h, s, l) =
            (field(cx), field(cx), field(cx), field(cx), field(cx), field(cx), field(cx));
        let mut subscriptions = Vec::new();
        for (input, group) in [
            (&hex, Fields::Hex),
            (&red, Fields::Rgb),
            (&green, Fields::Rgb),
            (&blue, Fields::Rgb),
            (&h, Fields::Hsl),
            (&s, Fields::Hsl),
            (&l, Fields::Hsl),
        ] {
            subscriptions.push(cx.subscribe_in(input, window, move |this: &mut Self, _, event, window, cx| match event {
                TextInputEvent::Changed => this.typed(group, cx),
                TextInputEvent::Submit => this.ok(window, cx),
                TextInputEvent::Cancel => this.close(window, cx),
                TextInputEvent::Leave(_)
                | TextInputEvent::SubmitBack
                | TextInputEvent::SubmitEverywhere
                | TextInputEvent::Tab { .. } => {}
            }));
        }
        let (hue, sat, val) = rgb_to_hsv(current);
        let previous = window.focused(cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut dialog = Self {
            focus,
            previous,
            tab: Tab::Custom,
            hue,
            sat,
            val,
            current,
            hex,
            red,
            green,
            blue,
            h,
            s,
            l,
            square: Rc::new(Cell::new(Bounds::default())),
            strip: Rc::new(Cell::new(Bounds::default())),
            dragging: None,
            on_ok,
            _subscriptions: subscriptions,
        };
        dialog.sync(None, cx);
        dialog
    }

    fn colour(&self) -> Rgb {
        hsv_to_rgb(self.hue, self.sat, self.val)
    }

    /// Take a colour by value, keeping the hue (and the saturation) where
    /// the value no longer says what it was.
    fn set_rgb(&mut self, rgb: Rgb) {
        let (hue, sat, val) = rgb_to_hsv(rgb);
        if sat > 0.0 && val > 0.0 {
            self.hue = hue;
        }
        if val > 0.0 {
            self.sat = sat;
        }
        self.val = val;
    }

    /// Write the colour into every group of fields but `except`.
    fn sync(&mut self, except: Option<Fields>, cx: &mut Context<Self>) {
        let rgb = self.colour();
        let set = |input: &Entity<TextInput>, value: String, cx: &mut Context<Self>| {
            input.update(cx, |input, cx| input.set_text(value, cx));
        };
        if except != Some(Fields::Hex) {
            set(&self.hex, format!("#{}", rgb.hex()), cx);
        }
        if except != Some(Fields::Rgb) {
            set(&self.red, rgb.r.to_string(), cx);
            set(&self.green, rgb.g.to_string(), cx);
            set(&self.blue, rgb.b.to_string(), cx);
        }
        if except != Some(Fields::Hsl) {
            let (_, s, l) = rgb_to_hsl(rgb);
            // The hue is the dialog's own, so a grey still shows the hue
            // the strip is on.
            let scaled = |v: f64| ((v * 255.0).round() as u32).min(255).to_string();
            set(&self.h, scaled(self.hue / 360.0), cx);
            set(&self.s, scaled(s), cx);
            set(&self.l, scaled(l), cx);
        }
        cx.notify();
    }

    /// A field was typed in. Nothing moves until the group reads as a
    /// colour, so a half typed number does not throw the picker about.
    fn typed(&mut self, group: Fields, cx: &mut Context<Self>) {
        let read = |input: &Entity<TextInput>, cx: &Context<Self>| input.read(cx).text().trim().parse::<u8>().ok();
        match group {
            Fields::Hex => {
                let Some(rgb) = Rgb::parse(self.hex.read(cx).text()) else { return };
                self.set_rgb(rgb);
            }
            Fields::Rgb => {
                let (Some(r), Some(g), Some(b)) = (read(&self.red, cx), read(&self.green, cx), read(&self.blue, cx)) else {
                    return;
                };
                self.set_rgb(Rgb::new(r, g, b));
            }
            Fields::Hsl => {
                let (Some(h), Some(s), Some(l)) = (read(&self.h, cx), read(&self.s, cx), read(&self.l, cx)) else {
                    return;
                };
                let hue = h as f64 / 255.0 * 360.0;
                self.set_rgb(hsl_to_rgb(hue, s as f64 / 255.0, l as f64 / 255.0));
                self.hue = hue;
            }
        }
        self.sync(Some(group), cx);
    }

    fn ok(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on_ok = self.on_ok.clone();
        on_ok(self.colour(), window, cx);
        self.close(window, cx);
    }

    /// Close, giving the keyboard back to whatever had it before, so a
    /// dialog underneath answers Enter and Escape again.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(previous) = self.previous.take() {
            window.focus(&previous, cx);
        }
        close_dialog(cx);
    }

    /// Tab and Shift+Tab move through the fields of the Custom tab.
    fn tab(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab != Tab::Custom {
            return;
        }
        let order = [&self.hex, &self.red, &self.green, &self.blue, &self.h, &self.s, &self.l];
        let handles: Vec<FocusHandle> = order.iter().map(|input| input.focus_handle(cx)).collect();
        let at = handles.iter().position(|handle| handle.is_focused(window));
        let next = match (at, back) {
            (None, false) => 0,
            (None, true) => handles.len() - 1,
            (Some(at), false) => (at + 1) % handles.len(),
            (Some(at), true) => (at + handles.len() - 1) % handles.len(),
        };
        window.focus(&handles[next], cx);
    }

    /// Follow the pointer while it drags the square or the strip.
    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let fraction = |bounds: Bounds<Pixels>, x: bool| -> f64 {
            let (from, length, now) = if x {
                (bounds.origin.x, bounds.size.width, at.x)
            } else {
                (bounds.origin.y, bounds.size.height, at.y)
            };
            if length <= px(0.0) { 0.0 } else { (f32::from(now - from) / f32::from(length)).clamp(0.0, 1.0) as f64 }
        };
        match self.dragging {
            Some(Drag::Square) => {
                let bounds = self.square.get();
                self.sat = fraction(bounds, true);
                self.val = 1.0 - fraction(bounds, false);
            }
            Some(Drag::Strip) => {
                // The bottom of the strip is red again; keep it as 0 so the
                // fields do not read 255 for the same colour as 0.
                self.hue = (fraction(self.strip.get(), false) * 360.0) % 360.0;
            }
            None => return,
        }
        self.sync(None, cx);
    }

    fn custom_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = *cx.colours();
        let hue_colour = gpui::hsla(self.hue as f32 / 360.0, 1.0, 0.5, 1.0);
        let (sat, val, hue) = (self.sat as f32, self.val as f32, self.hue as f32);
        let square_cell = self.square.clone();
        let square = div()
            .id("colour-square")
            .size(px(SQUARE))
            .flex_none()
            .cursor_crosshair()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.dragging = Some(Drag::Square);
                    this.drag_to(event.position, cx);
                }),
            )
            .child(
                canvas(
                    move |bounds, _, _| square_cell.set(bounds),
                    move |bounds, _, window, _| {
                        window.paint_quad(fill(bounds, hue_colour));
                        window.paint_quad(fill(
                            bounds,
                            linear_gradient(
                                90.0,
                                linear_color_stop(gpui::white(), 0.0),
                                linear_color_stop(gpui::hsla(0.0, 0.0, 1.0, 0.0), 1.0),
                            ),
                        ));
                        window.paint_quad(fill(
                            bounds,
                            linear_gradient(
                                180.0,
                                linear_color_stop(gpui::transparent_black(), 0.0),
                                linear_color_stop(gpui::black(), 1.0),
                            ),
                        ));
                        let centre = point(
                            bounds.origin.x + bounds.size.width * sat,
                            bounds.origin.y + bounds.size.height * (1.0 - val),
                        );
                        // A white ring inside a dark one, visible on any colour.
                        for (radius, colour) in [(px(6.0), gpui::black()), (px(5.0), gpui::white())] {
                            let ring = Bounds::new(centre - point(radius, radius), gpui::size(radius * 2.0, radius * 2.0));
                            window.paint_quad(quad(ring, radius, gpui::transparent_black(), px(1.5), colour, BorderStyle::Solid));
                        }
                    },
                )
                .size_full(),
            );
        let strip_cell = self.strip.clone();
        let strip = div()
            .id("colour-strip")
            .w(px(STRIP_W))
            .h(px(SQUARE))
            .flex_none()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.dragging = Some(Drag::Strip);
                    this.drag_to(event.position, cx);
                }),
            )
            .child(
                canvas(
                    move |bounds, _, _| strip_cell.set(bounds),
                    move |bounds, _, window, _| {
                        // Six bands, red to yellow to green to cyan to blue
                        // to magenta and back to red, each a straight blend
                        // between two pure hues, which is how hue runs.
                        let band = bounds.size.height / 6.0;
                        for index in 0..6 {
                            let from = gpui::hsla(index as f32 / 6.0, 1.0, 0.5, 1.0);
                            let to = gpui::hsla(((index + 1) % 6) as f32 / 6.0, 1.0, 0.5, 1.0);
                            let area = Bounds::new(
                                point(bounds.origin.x, bounds.origin.y + band * index as f32),
                                gpui::size(bounds.size.width, band + px(0.5)),
                            );
                            window.paint_quad(fill(
                                area,
                                linear_gradient(180.0, linear_color_stop(from, 0.0), linear_color_stop(to, 1.0)),
                            ));
                        }
                        let y = bounds.origin.y + bounds.size.height * (hue / 360.0);
                        let mark = Bounds::new(point(bounds.origin.x - px(2.0), y - px(3.0)), gpui::size(bounds.size.width + px(4.0), px(6.0)));
                        window.paint_quad(quad(mark, px(2.0), gpui::transparent_black(), px(1.5), gpui::black(), BorderStyle::Solid));
                    },
                )
                .size_full(),
            );

        let field = |label: &'static str, input: &Entity<TextInput>| {
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(div().w(px(38.0)).text_color(c.ink_soft).child(label))
                .child(div().w(px(52.0)).child(input.clone()))
        };
        let fields = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(div().flex().gap(px(10.0)).child(field("Hex:", &self.hex)))
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(field("Red:", &self.red))
                    .child(field("Green:", &self.green))
                    .child(field("Blue:", &self.blue)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(field("Hue:", &self.h))
                    .child(field("Sat:", &self.s))
                    .child(field("Lum:", &self.l)),
            );

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(div().flex().gap(px(10.0)).child(square).child(strip))
            .child(fields)
            .into_any_element()
    }

    /// Common colours: twelve hues at eight lightnesses, and a row of greys.
    fn standard_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = *cx.colours();
        let now = self.colour();
        let cell = |index: usize, rgb: Rgb, cx: &mut Context<Self>| {
            let selected = rgb == now;
            div()
                .id(("colour-standard", index))
                .size(px(20.0))
                .p(px(1.0))
                .border_1()
                .border_color(if selected { c.accent } else { gpui::transparent_black() })
                .hover(move |s| s.border_color(c.accent))
                .cursor_pointer()
                .tooltip(Tooltip::text(format!("{}, #{}", describe(rgb), rgb.hex())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_rgb(rgb);
                    this.sync(None, cx);
                }))
                .child(div().size_full().bg(rgb.hsla()).border_1().border_color(c.line_soft))
        };
        let mut rows = Vec::new();
        for (row, lightness) in [0.9, 0.8, 0.7, 0.6, 0.5, 0.4, 0.3, 0.2].into_iter().enumerate() {
            let cells: Vec<_> =
                (0..12).map(|column| cell(row * 12 + column, hsl_to_rgb(column as f64 * 30.0, 1.0, lightness), cx)).collect();
            rows.push(div().flex().children(cells));
        }
        let greys: Vec<_> =
            (0..12).map(|step| cell(200 + step, hsl_to_rgb(0.0, 0.0, 1.0 - step as f64 / 11.0), cx)).collect();
        rows.push(div().mt(px(6.0)).flex().children(greys));
        div().flex().flex_col().children(rows).into_any_element()
    }
}

impl Render for ColourDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = *cx.colours();
        let viewport = window.viewport_size();
        let this = cx.entity().downgrade();
        let body = match self.tab {
            Tab::Standard => self.standard_tab(cx),
            Tab::Custom => self.custom_tab(cx),
        };
        let tab_button = |id: &'static str, label: &'static str, tab: Tab| {
            let this = this.clone();
            Button::new(id, label).selected(self.tab == tab).ghost().on_click(move |_, _, cx| {
                let _ = this.update(cx, |dialog, cx| {
                    dialog.tab = tab;
                    cx.notify();
                });
            })
        };
        let preview = |label: &'static str, rgb: Rgb| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .child(div().w(px(64.0)).h(px(38.0)).bg(rgb.hsla()))
                .child(div().text_size(px(text::SMALL)).text_color(c.ink_soft).child(label))
        };
        let ok = {
            let this = this.clone();
            Button::new("colour-ok", "OK").primary().on_click(move |_, window, cx| {
                let _ = this.update(cx, |dialog, cx| dialog.ok(window, cx));
            })
        };
        let closer = || {
            let this = this.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |dialog, cx| dialog.close(window, cx));
            }
        };
        let cancel = Button::new("colour-cancel", "Cancel").on_click(closer());

        // While a drag is on, the window's own pointer events drive it, so a
        // fast pointer that leaves the square does not drop the drag.
        let tracker = self.dragging.map(|_| {
            let (moved, released) = (this.clone(), this.clone());
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx: &mut App| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let _ = moved.update(cx, |dialog, cx| {
                            if event.pressed_button == Some(MouseButton::Left) {
                                dialog.drag_to(event.position, cx);
                            } else {
                                dialog.dragging = None;
                                cx.notify();
                            }
                        });
                    });
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx: &mut App| {
                        if phase == DispatchPhase::Capture {
                            let _ = released.update(cx, |dialog, cx| {
                                dialog.dragging = None;
                                cx.notify();
                            });
                        }
                    });
                },
            )
            .absolute()
            .size_0()
        });

        let panel = crate::theme::panel(cx)
            .id("colour-dialog")
            .track_focus(&self.focus)
            .w(px(420.0))
            .flex()
            .flex_col()
            .text_size(px(text::BODY))
            .text_color(c.ink)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // Escape, Enter and Tab are this dialog's while it is up, not the
            // window's or a dialog underneath it. A text field answers Enter
            // and Escape itself (Submit, Cancel); these cover the rest.
            .on_action(cx.listener(|this, _: &crate::keymap::Cancel, window, cx| this.close(window, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let keys = &event.keystroke;
                let plain = !(keys.modifiers.control || keys.modifiers.alt || keys.modifiers.platform);
                match keys.key.as_str() {
                    "enter" if plain => this.ok(window, cx),
                    "tab" if plain => this.tab(keys.modifiers.shift, window, cx),
                    "escape" => this.close(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(16.0))
                    .h(px(40.0))
                    .border_b_1()
                    .border_color(c.line_soft)
                    .child(div().text_size(px(text::HEADING)).font_weight(gpui::FontWeight::SEMIBOLD).child("Colors"))
                    .child(Button::icon_only("colour-close", "win-close").tooltip("Close").on_click(closer())),
            )
            .child(
                div()
                    .flex()
                    .gap(px(4.0))
                    .px(px(16.0))
                    .pt(px(10.0))
                    .child(tab_button("colour-tab-standard", "Standard", Tab::Standard))
                    .child(tab_button("colour-tab-custom", "Custom", Tab::Custom)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(16.0))
                    .p(px(16.0))
                    .child(div().flex_1().child(body))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .justify_end()
                            .gap(px(4.0))
                            .child(preview("New", self.colour()))
                            .child(preview("Current", self.current)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(12.0))
                    .border_t_1()
                    .border_color(c.line_soft)
                    .child(ok)
                    .child(cancel),
            )
            .children(tracker);

        // Placed against the window rather than its parent, because the
        // control that opened it may sit in a ribbon or another dialog, and
        // above everything else that floats, that other dialog included.
        deferred(
            anchored().position(point(px(0.0), px(0.0))).child(
                div()
                    .id("colour-scrim")
                    .w(viewport.width)
                    .h(viewport.height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::hsla(0.0, 0.0, 0.0, 0.3))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(panel),
            ),
        )
        .with_priority(crate::floating::layer::MENU + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Rgb {
        Rgb::parse(text).expect("a colour")
    }

    #[test]
    fn hex_parses_with_or_without_the_hash_and_in_short_form() {
        assert_eq!(Rgb::parse("#1F4E79"), Some(Rgb::new(0x1F, 0x4E, 0x79)));
        assert_eq!(Rgb::parse(" 1f4e79 "), Some(Rgb::new(0x1F, 0x4E, 0x79)));
        assert_eq!(Rgb::parse("#f0a"), Some(Rgb::new(0xFF, 0x00, 0xAA)));
        assert_eq!(hex("c00000").hex(), "C00000");
        for bad in ["", "#", "12345", "1234567", "#GG0000", "auto", "+12345"] {
            assert_eq!(Rgb::parse(bad), None, "{bad:?} is not a colour");
        }
    }

    #[test]
    fn hsv_and_hsl_convert_both_ways_without_drift() {
        assert_eq!(rgb_to_hsv(Rgb::RED), (0.0, 1.0, 1.0));
        assert_eq!(hsv_to_rgb(120.0, 1.0, 1.0), Rgb::new(0, 255, 0));
        assert_eq!(hsv_to_rgb(240.0, 1.0, 0.5), Rgb::new(0, 0, 127));
        let (h, s, l) = rgb_to_hsl(hex("4472C4"));
        assert!((h - 218.4).abs() < 0.1 && (s - 0.520).abs() < 0.001 && (l - 0.5176).abs() < 0.001);
        assert_eq!(hsl_to_rgb(0.0, 0.0, 0.5), Rgb::new(127, 127, 127));
        assert_eq!(hsl_to_rgb(60.0, 1.0, 0.5), Rgb::new(255, 255, 0));
        // Every value survives the trip through both models, so typing a
        // colour into the dialog shows that colour back.
        for value in (0..0x0100_0000u32).step_by(0x010307) {
            let rgb = Rgb::from_u32(value);
            let (h, s, v) = rgb_to_hsv(rgb);
            assert_eq!(hsv_to_rgb(h, s, v), rgb, "HSV {value:06X}");
            let (h, s, l) = rgb_to_hsl(rgb);
            assert_eq!(hsl_to_rgb(h, s, l), rgb, "HSL {value:06X}");
        }
    }

    #[test]
    fn tints_and_shades_are_offices() {
        let column = |base: &str| -> Vec<String> {
            let rgb = hex(base);
            steps(rgb).iter().map(|step| step.apply(rgb).hex()).collect()
        };
        // Office 2013's Accent 1 and Accent 2 columns, and white and black.
        assert_eq!(column("4472C4"), ["DAE3F3", "B4C7E7", "8FAADC", "2F5597", "203864"]);
        assert_eq!(column("FFFFFF"), ["F2F2F2", "D9D9D9", "BFBFBF", "A6A6A6", "7F7F7F"]);
        assert_eq!(column("000000"), ["7F7F7F", "595959", "404040", "262626", "0D0D0D"]);
        assert_eq!(column("44546A"), ["D6DCE5", "ADB9CA", "8497B0", "333F50", "222A35"]);
        let labels: Vec<String> = steps(hex("4472C4")).iter().map(|step| step.label()).collect();
        assert_eq!(labels, ["Lighter 80%", "Lighter 60%", "Lighter 40%", "Darker 25%", "Darker 50%"]);
        // Very light and very dark colours get the wider steps.
        let labels: Vec<String> = steps(hex("E8E8E8")).iter().map(|step| step.label()).collect();
        assert_eq!(labels, ["Darker 10%", "Darker 25%", "Darker 50%", "Darker 75%", "Darker 90%"]);
        let labels: Vec<String> = steps(hex("0E2841")).iter().map(|step| step.label()).collect();
        assert_eq!(labels, ["Lighter 90%", "Lighter 75%", "Lighter 50%", "Lighter 25%", "Lighter 10%"]);
    }

    #[test]
    fn the_theme_falls_back_slot_by_slot_to_offices() {
        let theme = theme(|slot| (slot == "accent1").then_some(Rgb::new(1, 2, 3)));
        let slots: Vec<&str> = theme.iter().map(|colour| colour.slot.as_ref()).collect();
        assert_eq!(slots, ["lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6"]);
        assert_eq!(theme[4].rgb, Rgb::new(1, 2, 3));
        assert_eq!(theme[5].rgb, hex("E97132"));
        assert_eq!(theme[0].name, "Background 1");
    }

    #[test]
    fn highlights_map_to_and_from_the_fixed_ooxml_names() {
        assert_eq!(Highlight::ALL.len(), 15);
        for pen in Highlight::ALL {
            assert_eq!(Highlight::from_ooxml(pen.ooxml()), Some(pen));
        }
        assert_eq!(Highlight::BrightGreen.ooxml(), "green");
        assert_eq!(Highlight::Teal.ooxml(), "darkCyan");
        assert_eq!(Highlight::Gray25.ooxml(), "lightGray");
        assert_eq!(Highlight::from_ooxml("DARKBLUE"), Some(Highlight::DarkBlue));
        assert_eq!(Highlight::from_ooxml("white"), None);
        assert_eq!(Highlight::from_ooxml("none"), None);
        assert_eq!(Highlight::Pink.rgb(), hex("FF00FF"));
    }

    #[test]
    fn colours_are_named_the_way_a_tooltip_reads() {
        assert_eq!(describe(Rgb::RED), "Red");
        assert_eq!(describe(hex("FFFFFF")), "White");
        assert_eq!(describe(hex("000000")), "Black");
        assert_eq!(describe(hex("808080")), "Gray");
        assert_eq!(describe(hex("0070C0")), "Blue");
        assert_eq!(describe(hex("002060")), "Dark Blue");
        assert_eq!(describe(hex("00B050")), "Green");
        assert_eq!(describe(hex("FFC000")), "Gold");
    }

    #[test]
    fn the_swatch_in_use_is_the_one_outlined() {
        let accent = Choice::Theme { slot: "accent1".into(), step: None, rgb: hex("156082") };
        let palette = Palette::colours(theme(|_| None)).current(Some(accent.clone()));
        assert!(palette.is_current(&accent));
        assert!(!palette.is_current(&Choice::Colour(hex("156082"))), "a theme colour is not its value");
        let palette = Palette::colours(theme(|_| None)).current(Some(Choice::Colour(hex("C00000"))));
        assert!(palette.is_current(&Choice::Colour(hex("C00000"))));
        assert!(!palette.is_current(&Choice::Automatic));
        let pens = Palette::highlights().current(Some(Choice::Highlight(Highlight::Yellow)));
        assert!(pens.is_current(&Choice::Highlight(Highlight::Yellow)));
        assert!(!pens.is_current(&Choice::Highlight(Highlight::Red)));
    }

    #[test]
    fn a_box_says_what_it_holds() {
        let palette = Palette::colours(theme(|_| None)).automatic("Automatic", Rgb::BLACK);
        assert_eq!(palette.caption(&Choice::Automatic), "Automatic");
        assert_eq!(palette.caption(&Choice::Colour(hex("C00000"))), "Dark Red");
        assert_eq!(palette.caption(&Choice::Colour(hex("123456"))), "#123456");
        let tint = Choice::Theme { slot: "accent2".into(), step: Some(Step::lighter(40)), rgb: hex("F4B183") };
        assert_eq!(palette.caption(&tint), "Accent 2, Lighter 40%");
    }
}
