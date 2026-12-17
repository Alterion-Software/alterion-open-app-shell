//! The palette, and the few style helpers every surface is built from.
//!
//! The layout follows Microsoft Word (a ribbon over a page on a desk) but the
//! palette is Alterion's: near-black surfaces,
//! a muted teal accent and pale teal text, taken from the Alterion website.
//!
//! The token table below is the one place a colour is written down. It used to
//! feed a generated `:root` block in a stylesheet; under gpui there is no
//! stylesheet, so the same table now feeds [`Colours`], a struct of `Hsla`
//! values that every view reads through the [`Theme`] global. The names are
//! kept exactly as CSS spelled them, because the old rules in
//! `dioxus-ref/src/theme.rs` are still the reference for what each surface
//! looked like, and a port reads much better when `var(--line-soft)` there is
//! `colours.line_soft` here.

use gpui::{
    App, BoxShadow, Div, Global, Hsla, SharedString, Styled, Window, WindowAppearance, div,
    hsla, point, px,
};

/// What a custom property holds.
///
/// Worth telling apart, because the whole reason the palette is data is that
/// something outside a stylesheet wants to read it, and what that something
/// wants is almost always a paint. Three of these are not paints: two font
/// stacks and a drop shadow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    /// A paint.
    Colour,
    /// Anything else the old sheet needed.
    NotAColour,
}

/// One custom property, in both palettes.
pub struct Token {
    /// The name as CSS spelled it, leading dashes included, so the table reads
    /// the same way the old sheet did.
    pub name: &'static str,
    /// What the dark palette says. Every token has this, and it is what an
    /// unanswered light token falls back to.
    pub dark: &'static str,
    /// What the light palette says, where it says anything at all. `None`
    /// means light keeps the dark value, which it does for the two font stacks
    /// and for `--on-bar`, whose bars are a mid tone in both palettes and so
    /// want the same ink on them either way.
    pub light: Option<&'static str>,
    pub kind: TokenKind,
}

impl Token {
    /// A paint the two palettes disagree about, which is nearly all of them.
    const fn colour(name: &'static str, dark: &'static str, light: &'static str) -> Self {
        Self { name, dark, light: Some(light), kind: TokenKind::Colour }
    }

    /// A paint that is the same whichever palette is up.
    const fn colour_either_way(name: &'static str, value: &'static str) -> Self {
        Self { name, dark: value, light: None, kind: TokenKind::Colour }
    }

    /// Something that is not a paint, that the two palettes disagree about.
    const fn other(name: &'static str, dark: &'static str, light: &'static str) -> Self {
        Self { name, dark, light: Some(light), kind: TokenKind::NotAColour }
    }

    /// Something that is not a paint and is the same either way.
    const fn other_either_way(name: &'static str, value: &'static str) -> Self {
        Self { name, dark: value, light: None, kind: TokenKind::NotAColour }
    }
}

/// The palette, in the order the old `:root` block declared it.
///
/// `static` rather than `const` on purpose. A `const` array is copied at every
/// mention, so a reference into one borrows a temporary and cannot be handed
/// back; the resolver returns `&'static str` out of these entries.
static PALETTE: [Token; 46] = [
    // ---- Alterion palette --------------------------------------------
    Token::colour("--bg", "#0d0f10", "#eaefef"),
    Token::colour("--surface", "#131718", "#ffffff"),
    Token::colour("--surface-2", "#0d1a1a", "#f2f7f7"),
    Token::colour("--surface-3", "#171d1e", "#f7fafa"),
    Token::colour("--surface-4", "#1b2223", "#ffffff"),
    // The accent darkens rather than staying put when the palette flips: a mid
    // teal that reads well on near-black has too little contrast against white
    // to carry text or a focus ring.
    Token::colour("--accent", "#81b5b5", "#2f5f5e"),
    Token::colour("--accent-bright", "#a5d3d3", "#1e4746"),
    // Ink for text sitting on the accent or the contextual colour. Those are
    // the pale elements on this palette, so it is the dark one. It flips with
    // the palette; anything hardcoding a colour here is a bug waiting for a
    // theme.
    Token::colour("--on-accent", "#0b1414", "#f4f8f8"),
    // Ink for text sitting on a chart bar. The bars are a mid tone in both
    // palettes, so unlike --on-accent this does not flip.
    Token::colour_either_way("--on-bar", "#f2f7f7"),
    Token::colour("--accent-dim", "rgba(129, 181, 181, 0.14)", "rgba(47, 95, 94, 0.10)"),
    Token::colour("--accent-line", "rgba(129, 181, 181, 0.42)", "rgba(47, 95, 94, 0.38)"),
    Token::colour("--contextual", "#8aa2c4", "#45699b"),
    Token::colour("--line", "#27302f", "#d2dedd"),
    Token::colour("--line-soft", "#1d2425", "#e6eded"),
    Token::colour("--ink", "#d8e7e8", "#10201f"),
    Token::colour("--ink-soft", "#8fafaf", "#4a6362"),
    Token::colour("--ink-faint", "#5f7676", "#7b9291"),
    Token::colour("--hover", "rgba(216, 231, 232, 0.065)", "rgba(16, 32, 31, 0.055)"),
    Token::colour("--pressed", "rgba(216, 231, 232, 0.12)", "rgba(16, 32, 31, 0.10)"),
    Token::colour("--selection", "rgba(129, 181, 181, 0.17)", "rgba(47, 95, 94, 0.13)"),
    Token::colour("--selection-line", "rgba(129, 181, 181, 0.55)", "rgba(47, 95, 94, 0.5)"),
    // The one token in the palette that names another rather than a value, and
    // the reason the resolver follows a name instead of reading a field.
    Token::colour("--focus", "var(--accent)", "var(--accent)"),
    // The same line the panels are outlined with. It was a shade darker than
    // that, which on this surface read as no line at all.
    Token::colour("--grid-line", "#27302f", "#d2dedd"),
    Token::colour("--grid-header", "#171d1e", "#f2f7f7"),
    Token::colour("--nonworking", "rgba(216, 231, 232, 0.032)", "rgba(16, 32, 31, 0.038)"),
    // ---- the page -----------------------------------------------------
    // Paper, and the ink on it. White on the light palette because paper is
    // white; not white on the dark one, because a lit rectangle on a dark
    // desk is the thing dark mode exists to avoid. The page is a surface like
    // any other and flips like one.
    Token::colour("--paper", "#15191a", "#ffffff"),
    // Tracked changes. The two colours Word uses, dark enough to read on
    // paper and lifted on the dark palette, where the same values go muddy.
    Token::colour("--revised-in", "#7aa7e0", "#2b579a"),
    Token::colour("--revised-out", "#e08a8f", "#a4373a"),
    // ---- chart --------------------------------------------------------
    Token::colour("--bar", "#3f7d7d", "#4b8b8b"),
    Token::colour("--bar-edge", "#6aadad", "#2f5f5e"),
    Token::colour("--bar-progress", "#a5d3d3", "#1e4746"),
    Token::colour("--bar-critical", "#9d474d", "#b3565c"),
    Token::colour("--bar-critical-edge", "#d9636a", "#8b393f"),
    Token::colour("--bar-progress-critical", "#e79aa0", "#7a2f34"),
    Token::colour("--bar-summary", "#cfe3e3", "#20403f"),
    Token::colour("--bar-inactive", "#414c4c", "#b9c6c6"),
    Token::colour("--baseline", "#6b7f7f", "#8aa3a2"),
    Token::colour("--slack", "#4d6060", "#a9bdbc"),
    Token::colour("--today", "#d9636a", "#b3565c"),
    Token::colour("--link-arrow", "#7e9a9a", "#6d8786"),
    Token::colour("--danger", "#d9636a", "#ac5157"),
    Token::colour("--danger-bg", "rgba(217, 99, 106, 0.12)", "rgba(172, 81, 87, 0.10)"),
    Token::colour("--warn", "#d9b06a", "#9d6f16"),
    Token::other("--shadow", "0 12px 34px rgba(0, 0, 0, 0.55)", "0 12px 30px rgba(16, 32, 31, 0.18)"),
    // Families are listed most-wanted first, as the old sheet did. gpui takes
    // one family name, not a stack, so only the first is used for drawing; the
    // rest stay as the record of what the sheet asked for.
    Token::other_either_way(
        "--font",
        "\"Inter Variable\", \"Segoe UI\", \"Noto Sans\", \"DejaVu Sans\", \"Liberation Sans\", sans-serif",
    ),
    Token::other_either_way(
        "--mono",
        "ui-monospace, \"Cascadia Mono\", \"JetBrains Mono\", Consolas, monospace",
    ),
];

/// One of the two palettes, as something that can be asked for a value.
///
/// Separate from `ThemeChoice` because the two are different questions. A
/// choice includes "whatever the desktop says", which is not a palette until
/// something has answered it; this is the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Palette {
    Dark,
    Light,
}

/// How many names deep a token is followed before it is called a cycle.
const MAX_HOPS: usize = 4;

fn token(name: &str) -> Option<&'static Token> {
    PALETTE.iter().find(|token| token.name == name)
}

impl Palette {
    fn stated(self, token: &Token) -> &'static str {
        match self {
            Palette::Dark => token.dark,
            Palette::Light => token.light.unwrap_or(token.dark),
        }
    }

    /// The value of a token in this palette, with any `var()` followed until
    /// it lands on something literal. `None` for a name the palette does not
    /// have, and for a chain that never ends.
    pub fn value(self, name: &str) -> Option<&'static str> {
        let mut at = token(name)?;
        for _ in 0..MAX_HOPS {
            let value = self.stated(at);
            let Some(inner) = value.strip_prefix("var(").and_then(|v| v.strip_suffix(')')) else {
                return Some(value);
            };
            at = token(inner.trim())?;
        }
        None
    }

    /// The literal colour a token stands for, as CSS text, or `None` if that
    /// name is not a colour. Still wanted by the code that writes SVG markup
    /// (the backstage previews), where a colour has to be spelled out.
    pub fn colour(self, name: &str) -> Option<&'static str> {
        match token(name) {
            Some(found) if found.kind == TokenKind::Colour => self.value(name),
            _ => None,
        }
    }

    /// The literal colour for a token, for SVG markup that cannot take a
    /// `var()`. `currentColor` for a mistake, so it shows up as a shape in the
    /// wrong colour rather than as a black one.
    pub fn paint(self, name: &str) -> &'static str {
        self.colour(name).unwrap_or("currentColor")
    }

    /// The same, for a value that may or may not be naming a token.
    ///
    /// Colours that ride with the document rather than the program come
    /// through here: an annotation's stroke is a string somebody typed or a
    /// token the defaults chose, and the document has no idea which palette
    /// is up.
    pub fn literal(self, value: &str) -> &str {
        match value.strip_prefix("var(").and_then(|v| v.strip_suffix(')')) {
            Some(name) => self.paint(name.trim()),
            None => value,
        }
    }

    /// Any CSS colour, token or literal, as a gpui colour. `None` when it is
    /// neither, so the caller decides what a bad document colour falls back
    /// to.
    pub fn resolve(self, value: &str) -> Option<Hsla> {
        parse_colour(self.literal(value))
    }

    /// A token as a gpui colour. A name that is not a colour, or a value that
    /// does not parse, is a mistake in this program, and there is a test that
    /// every colour token parses; magenta is what ships if that test is ever
    /// weakened, so the mistake is visible rather than black.
    pub fn hsla(self, name: &str) -> Hsla {
        self.colour(name).and_then(parse_colour).unwrap_or(hsla(0.83, 1.0, 0.5, 1.0))
    }
}

/// A CSS colour as gpui wants it: `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb()` and
/// `rgba()`. The palette uses only the first two forms and `rgba()`; the rest
/// are here because plan colours (annotations, bar styles) come from people.
pub fn parse_colour(text: &str) -> Option<Hsla> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        let digits: Vec<u8> = hex
            .chars()
            .map(|c| c.to_digit(16).map(|d| d as u8))
            .collect::<Option<_>>()?;
        let (r, g, b, a) = match digits.as_slice() {
            [r, g, b] => (r * 17, g * 17, b * 17, 255),
            [r1, r2, g1, g2, b1, b2] => (r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2, 255),
            [r1, r2, g1, g2, b1, b2, a1, a2] => {
                (r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2, a1 * 16 + a2)
            }
            _ => return None,
        };
        return Some(rgba_to_hsla(r as f32, g as f32, b as f32, a as f32 / 255.0));
    }
    let inner = text
        .strip_prefix("rgba(")
        .or_else(|| text.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<f32> = inner
        .split(',')
        .map(|part| part.trim().parse::<f32>().ok())
        .collect::<Option<_>>()?;
    match parts.as_slice() {
        [r, g, b] => Some(rgba_to_hsla(*r, *g, *b, 1.0)),
        [r, g, b, a] => Some(rgba_to_hsla(*r, *g, *b, *a)),
        _ => None,
    }
}

fn rgba_to_hsla(r: f32, g: f32, b: f32, a: f32) -> Hsla {
    gpui::Rgba { r: r / 255.0, g: g / 255.0, b: b / 255.0, a: a.clamp(0.0, 1.0) }.into()
}

/// Declares [`Colours`] from token names, so the struct and the table cannot
/// drift: a field is a token, by the name CSS used.
macro_rules! colours {
    ($($field:ident = $name:literal),* $(,)?) => {
        /// Every colour token of one palette, resolved to `Hsla`.
        ///
        /// Field names are the CSS names with the dashes turned to
        /// underscores, so `var(--line-soft)` in the old sheet is
        /// `colours.line_soft` here.
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub struct Colours {
            $(pub $field: Hsla,)*
        }

        impl Colours {
            pub fn of(palette: Palette) -> Self {
                Self { $($field: palette.hsla($name),)* }
            }
        }

        #[cfg(test)]
        const COLOUR_FIELDS: &[&str] = &[$($name),*];
    };
}

colours! {
    bg = "--bg",
    surface = "--surface",
    surface_2 = "--surface-2",
    surface_3 = "--surface-3",
    surface_4 = "--surface-4",
    accent = "--accent",
    accent_bright = "--accent-bright",
    on_accent = "--on-accent",
    on_bar = "--on-bar",
    accent_dim = "--accent-dim",
    accent_line = "--accent-line",
    contextual = "--contextual",
    line = "--line",
    line_soft = "--line-soft",
    ink = "--ink",
    ink_soft = "--ink-soft",
    ink_faint = "--ink-faint",
    hover = "--hover",
    pressed = "--pressed",
    selection = "--selection",
    selection_line = "--selection-line",
    focus = "--focus",
    grid_line = "--grid-line",
    grid_header = "--grid-header",
    nonworking = "--nonworking",
    paper = "--paper",
    revised_in = "--revised-in",
    revised_out = "--revised-out",
    bar = "--bar",
    bar_edge = "--bar-edge",
    bar_progress = "--bar-progress",
    bar_critical = "--bar-critical",
    bar_critical_edge = "--bar-critical-edge",
    bar_progress_critical = "--bar-progress-critical",
    bar_summary = "--bar-summary",
    bar_inactive = "--bar-inactive",
    baseline = "--baseline",
    slack = "--slack",
    today = "--today",
    link_arrow = "--link-arrow",
    danger = "--danger",
    danger_bg = "--danger-bg",
    warn = "--warn",
}

/// Type sizes, in logical pixels, as the old sheet used them. The body was
/// 12px; the rest are the sizes that recur across the rules.
pub mod text {
    /// Body text, the default for the whole window.
    pub const BODY: f32 = 12.0;
    /// Status bar, chips, secondary notes.
    pub const SMALL: f32 = 11.0;
    /// Dialog and backstage headings.
    pub const HEADING: f32 = 15.0;
    /// Field descriptions, timescale labels.
    pub const TINY: f32 = 10.0;
}

/// The heights the old sheet fixed, which the layout is built around.
pub mod metrics {
    /// The title bar, and the window buttons in it.
    pub const TITLE_BAR_H: f32 = 30.0;
    /// One window button's width.
    pub const WINDOW_BUTTON_W: f32 = 44.0;
    /// The status bar along the bottom.
    pub const STATUS_BAR_H: f32 = 24.0;
    /// Rounding of buttons and inputs.
    pub const RADIUS: f32 = 4.0;
    /// Rounding of panels, menus and dialogs.
    pub const PANEL_RADIUS: f32 = 6.0;
}

/// The palette that is up, as a gpui global.
///
/// A global rather than a field on `AppState`, because every element in the
/// window reads it and none of them should need the plan's state in hand to
/// pick a colour. It is set by [`sync`] at the top of the root view's render,
/// before any child renders, so a change of theme reaches the whole tree in
/// the same frame.
#[derive(Debug, Clone)]
pub struct Theme {
    pub palette: Palette,
    pub colours: Colours,
    /// The family everything is drawn in: the bundled Inter, registered at
    /// start up by `fonts::register`.
    pub font: SharedString,
    pub mono: SharedString,
}

impl Global for Theme {}

impl Theme {
    pub fn new(palette: Palette) -> Self {
        Self {
            palette,
            colours: Colours::of(palette),
            font: crate::fonts::UI_FAMILY.into(),
            mono: first_family(palette.value("--mono").unwrap_or("monospace")).into(),
        }
    }

    /// The drop shadow under menus, popovers and dialogs. Built from the token
    /// rather than written again, so the two palettes keep their different
    /// depths.
    pub fn shadow(&self) -> Vec<BoxShadow> {
        let (y, blur, colour) = match self.palette {
            Palette::Dark => (12.0, 34.0, hsla(0.0, 0.0, 0.0, 0.55)),
            Palette::Light => (12.0, 30.0, rgba_to_hsla(16.0, 32.0, 31.0, 0.18)),
        };
        vec![BoxShadow {
            color: colour,
            offset: point(px(0.0), px(y)),
            blur_radius: px(blur),
            spread_radius: px(0.0),
            inset: false,
        }]
    }
}

/// The first family of a CSS font stack, without its quotes.
fn first_family(stack: &str) -> String {
    stack
        .split(',')
        .next()
        .unwrap_or("sans-serif")
        .trim()
        .trim_matches('"')
        .to_string()
}

/// Reading the theme from anywhere that has the app in hand.
pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
    /// Shorthand for `theme().colours`, which is nearly every use.
    fn colours(&self) -> &Colours {
        &self.theme().colours
    }
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.global::<Theme>()
    }
}

/// Make the global agree with the choice and the desktop.
///
/// Called at the top of the root view's render. Cheap when nothing changed:
/// it compares one enum and returns. Following the desktop is a question for
/// the window, which knows what appearance it was given; the old build had no
/// way to ask and painted System as dark.
pub fn sync(choice: ThemeChoice, window: &Window, cx: &mut App) {
    let wanted = choice.resolve(window.appearance());
    if cx.try_global::<Theme>().map(|theme| theme.palette) != Some(wanted) {
        cx.set_global(Theme::new(wanted));
    }
}

/// Which palette to paint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeChoice {
    /// Follow whatever the desktop asks for, and change with it.
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    pub const ORDER: [ThemeChoice; 3] =
        [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark];

    pub fn label(self) -> &'static str {
        match self {
            ThemeChoice::System => "System",
            ThemeChoice::Light => "Light",
            ThemeChoice::Dark => "Dark",
        }
    }

    pub fn from_label(label: &str) -> Self {
        Self::ORDER
            .into_iter()
            .find(|choice| choice.label() == label)
            .unwrap_or_default()
    }

    /// The palette this choice means, given what the desktop asked for.
    pub fn resolve(self, appearance: WindowAppearance) -> Palette {
        match self {
            ThemeChoice::Light => Palette::Light,
            ThemeChoice::Dark => Palette::Dark,
            ThemeChoice::System => match appearance {
                WindowAppearance::Light | WindowAppearance::VibrantLight => Palette::Light,
                WindowAppearance::Dark | WindowAppearance::VibrantDark => Palette::Dark,
            },
        }
    }
}

// ---- style helpers ---------------------------------------------------------
//
// Small on purpose. Each is the base look of one recurring surface from the
// old sheet; callers add sizes, padding and children. Anything interactive
// (a button with hover and press states) lives in `controls`, not here.

/// A raised panel: a menu, a popover, a dialog body. `.ctxmenu` and `.dialog`
/// in the old sheet.
pub fn panel(cx: &App) -> Div {
    let t = cx.theme();
    div()
        .bg(t.colours.surface)
        .border_1()
        .border_color(t.colours.line)
        .rounded(px(metrics::PANEL_RADIUS))
        .shadow(t.shadow())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The palette exactly as the stylesheet carried it before the palette
    /// became data, captured from the file itself and never touched since.
    const AS_IT_WAS: &str = include_str!("palette-as-it-was.css");

    #[test]
    fn every_colour_token_parses_in_both_palettes() {
        for token in PALETTE.iter().filter(|t| t.kind == TokenKind::Colour) {
            for palette in [Palette::Dark, Palette::Light] {
                let value = palette.colour(token.name).expect(token.name);
                assert!(
                    parse_colour(value).is_some(),
                    "{} in {palette:?} is {value:?}, which does not parse",
                    token.name
                );
            }
        }
    }

    #[test]
    fn the_struct_carries_every_colour_token() {
        let colour_tokens: Vec<&str> = PALETTE
            .iter()
            .filter(|t| t.kind == TokenKind::Colour)
            .map(|t| t.name)
            .collect();
        assert_eq!(COLOUR_FIELDS, colour_tokens.as_slice());
    }

    #[test]
    fn the_dark_values_are_the_ones_the_old_sheet_carried() {
        // Every dark colour in the captured sheet's first `:root` block is in
        // the table, with the same value.
        let block = AS_IT_WAS.split(":root {").nth(1).expect("a :root block");
        let block = block.split('}').next().unwrap_or_default();
        let mut seen = 0;
        for declaration in block.split(';') {
            let Some((name, value)) = declaration.split_once(':') else {
                continue;
            };
            let name = name.split("*/").last().unwrap_or(name).trim();
            if !name.starts_with("--") {
                continue;
            }
            let found = token(name).unwrap_or_else(|| panic!("{name} is missing"));
            // The font stacks have changed since the capture on purpose (the
            // bundled family leads now); only the paints are held to it.
            if found.kind != TokenKind::Colour {
                continue;
            }
            assert_eq!(found.dark, value.trim(), "{name}");
            seen += 1;
        }
        assert!(seen > 30, "only {seen} declarations were compared");
    }

    #[test]
    fn hex_and_rgba_parse_to_the_same_colour() {
        let hex = parse_colour("#81b5b5").unwrap();
        let rgb = parse_colour("rgba(129, 181, 181, 1)").unwrap();
        assert!((hex.h - rgb.h).abs() < 1e-4 && (hex.l - rgb.l).abs() < 1e-4);
        assert!(parse_colour("#zzz").is_none());
        assert!(parse_colour("puce").is_none());
    }

    #[test]
    fn focus_follows_the_accent() {
        for palette in [Palette::Dark, Palette::Light] {
            assert_eq!(palette.value("--focus"), palette.value("--accent"));
        }
    }

    #[test]
    fn system_follows_the_desktop() {
        assert_eq!(ThemeChoice::System.resolve(WindowAppearance::Light), Palette::Light);
        assert_eq!(ThemeChoice::System.resolve(WindowAppearance::Dark), Palette::Dark);
        assert_eq!(ThemeChoice::Dark.resolve(WindowAppearance::Light), Palette::Dark);
    }
}
