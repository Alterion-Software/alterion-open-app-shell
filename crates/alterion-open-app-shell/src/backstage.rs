//! The backstage's frame and the pieces its pages are built from: headings,
//! option rows, read-only fields, cards and tiles, and the About page.
//!
//! The pages themselves (Info, New, Open, Print, Export, the options the
//! application has) are the application's, built from these so that every
//! application's File menu reads as one family.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use chrono::Datelike;
use gpui::{
    AnyElement, App, Context, Div, ElementId, Entity, FontWeight, Focusable, SharedString, Stateful, Window,
    div, prelude::*, px,
};

use crate::controls::{Button, TextInput, TextInputEvent};
use crate::theme::{ActiveTheme, metrics};

// ------------------------------------------------------------ shared pieces
//
// One function per recurring piece, so every page draws the same heading, the
// same hint and the same row the same way.

/// The page's name, large and light.
pub fn title(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(30.0))
        .font_weight(FontWeight::LIGHT)
        .text_color(cx.colours().ink)
        .mb(px(20.0))
        .child(text.into())
}

/// A heading within a page.
pub fn sub(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(14.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.colours().ink)
        .mt(px(24.0))
        .mb(px(10.0))
        .child(text.into())
}

/// The quiet explanation under a control.
pub fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .mt(px(10.0))
        .text_size(px(11.0))
        .line_height(px(16.5))
        .text_color(cx.colours().ink_soft)
        .child(text.into())
}

/// A heading on an Options page. `first` drops the space above it.
pub fn opt_head(text: impl Into<SharedString>, first: bool, cx: &App) -> Div {
    let c = cx.colours();
    div()
        .when(!first, |d| d.mt(px(26.0)))
        .mb(px(12.0))
        .pb(px(7.0))
        .border_b_1()
        .border_color(c.line)
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.ink)
        .child(text.into())
}

/// Something worth reading, in the accent box.
pub fn opt_note(text: impl Into<SharedString>, cx: &App) -> Div {
    let c = cx.colours();
    div()
        .mb(px(14.0))
        .px(px(12.0))
        .py(px(8.0))
        .border_1()
        .border_color(c.accent_line)
        .bg(c.accent_dim)
        .rounded(px(6.0))
        .text_size(px(11.5))
        .text_color(c.ink)
        .child(text.into())
}

/// A line under a setting, indented to sit under its control.
pub fn opt_aside(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .mt(px(-4.0))
        .mb(px(12.0))
        .ml(px(226.0))
        .max_w(px(520.0))
        .text_size(px(11.0))
        .line_height(px(17.0))
        .text_color(cx.colours().ink_soft)
        .child(text.into())
}

/// A rule between parts of a page.
pub fn sep(cx: &App) -> Div {
    div().h(px(1.0)).my(px(14.0)).bg(cx.colours().grid_line)
}

/// A label and a control on one line.
pub fn field_row(label: &'static str, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .my(px(10.0))
        .max_w(px(680.0))
        .child(
            div()
                .w(px(120.0))
                .flex_none()
                .text_color(cx.colours().ink_soft)
                .child(label),
        )
}

/// A box that looks like an input and cannot be typed into.
pub fn read_only(text: impl Into<SharedString>, cx: &App) -> Div {
    let c = cx.colours();
    div()
        .flex_1()
        .min_w_0()
        .px(px(6.0))
        .py(px(3.0))
        .bg(c.surface_2)
        .border_1()
        .border_color(c.line)
        .rounded(px(metrics::RADIUS))
        .text_color(c.ink_soft)
        .overflow_hidden()
        .whitespace_nowrap()
        .child(text.into())
}

/// Something that is wrong, or about to be, with the warning glyph.
pub fn info_alert(message: impl Into<SharedString>, cx: &App) -> Div {
    let c = cx.colours();
    div()
        .flex()
        .items_start()
        .gap(px(12.0))
        .px(px(14.0))
        .py(px(11.0))
        .mb(px(18.0))
        .max_w(px(740.0))
        .bg(c.danger_bg)
        .border_1()
        .border_color(c.danger.opacity(0.4))
        .rounded(px(6.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .child(crate::icons::icon("warning", 18.0, cx).text_color(c.danger).flex_none())
        .child(div().flex_1().min_w_0().child(message.into()))
}

/// A row of tiles: a few figures, large.
pub fn stat_tiles(figures: Vec<(&'static str, String)>, cx: &App) -> Div {
    let c = *cx.colours();
    div()
        .flex()
        .flex_wrap()
        .gap(px(10.0))
        .max_w(px(740.0))
        .mb(px(20.0))
        .children(figures.into_iter().map(move |(label, value)| {
            div()
                .flex_1()
                .min_w(px(112.0))
                .max_w(px(180.0))
                .px(px(14.0))
                .py(px(12.0))
                .bg(c.surface_2)
                .border_1()
                .border_color(c.line)
                .rounded(px(8.0))
                .child(
                    div()
                        .text_size(px(17.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.ink)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(value),
                )
                .child(
                    div()
                        .mt(px(4.0))
                        .text_size(px(9.5))
                        .text_color(c.ink_faint)
                        .child(label.to_uppercase()),
                )
        }))
}

/// A titled card of label and value lines.
pub fn info_card(heading: &'static str, lines: Vec<(String, String)>, cx: &App) -> Div {
    let c = *cx.colours();
    let count = lines.len();
    div()
        .px(px(16.0))
        .pt(px(14.0))
        .pb(px(6.0))
        .bg(c.surface_2)
        .border_1()
        .border_color(c.line)
        .rounded(px(8.0))
        .when(!heading.is_empty(), |card| {
            card.child(
                div()
                    .mb(px(10.0))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.accent)
                    .child(heading.to_uppercase()),
            )
        })
        .children(lines.into_iter().enumerate().map(move |(index, (k, v))| {
            div()
                .flex()
                .justify_between()
                .gap(px(14.0))
                .py(px(7.0))
                .when(index + 1 < count, |line| line.border_b_1().border_color(c.line_soft))
                .text_size(px(12.0))
                .child(div().text_color(c.ink_soft).child(k))
                .child(div().min_w_0().text_color(c.ink).text_right().child(v))
        }))
}

/// What the last action on this page did.
pub fn confirmation(message: Option<impl Into<SharedString>>, cx: &App) -> Option<Div> {
    let c = cx.colours();
    let message: SharedString = message?.into();
    Some(
        div()
            .max_w(px(680.0))
            .my(px(12.0))
            .px(px(12.0))
            .py(px(8.0))
            .bg(c.accent_dim)
            .border_1()
            .border_color(c.accent_line)
            .rounded(px(4.0))
            .text_size(px(12.0))
            .text_color(c.accent_bright)
            .child(message),
    )
}

/// A quiet text button in the accent.
pub fn link_button(
    id: impl Into<ElementId>,
    label: &'static str,
    cx: &App,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = *cx.colours();
    div()
        .id(id)
        .px(px(4.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .text_size(px(12.0))
        .text_color(c.accent)
        .hover(move |s| s.bg(c.accent_dim).text_color(c.accent_bright))
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(label)
}

/// One labelled setting row: the name and its hint on the left, the control
/// filling the rest.
pub fn setting(
    label: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let c = cx.colours();
    let hint: SharedString = hint.into();
    div()
        .flex()
        .items_start()
        .gap(px(16.0))
        .mb(px(12.0))
        .child(
            div()
                .w(px(210.0))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .pt(px(6.0))
                .child(div().text_size(px(12.0)).text_color(c.ink).child(label.into()))
                .when(!hint.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(10.5))
                            .line_height(px(14.0))
                            .text_color(c.ink_faint)
                            .child(hint),
                    )
                }),
        )
        .child(div().flex_1().min_w_0().flex().child(div().flex_1().min_w_0().child(control)))
}

/// A tick box and its label. Clicking anywhere on the row toggles it, which
/// is what `toggle` is told.
///
/// Public because the welcome pages use the same row.
pub fn opt_check(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    toggle: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let c = *cx.colours();
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(7.0))
        .h(px(26.0))
        .px(px(5.0))
        .rounded(px(3.0))
        .text_size(px(11.0))
        .whitespace_nowrap()
        .hover(move |s| s.bg(c.hover))
        .on_click(move |_, window, cx| toggle(window, cx))
        .child(
            div()
                .size(px(12.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(2.0))
                .border_1()
                .border_color(if on { c.accent } else { c.ink_faint })
                .when(on, |b| {
                    b.bg(c.accent)
                        .child(crate::icons::icon("check", 9.0, cx).text_color(c.on_accent))
                }),
        )
        .child(label.into())
}

/// A small label over a control, for the narrow Print settings column.
pub fn labelled(label: &'static str, control: impl IntoElement, cx: &App) -> Div {
    div()
        .mt(px(14.0))
        .child(
            div()
                .mb(px(5.0))
                .text_size(px(10.5))
                .text_color(cx.colours().ink_faint)
                .child(label.to_uppercase()),
        )
        .child(control)
}

/// What a field reports to its holder: each keystroke, or the value settled
/// (Enter, or the focus moving away).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    Keystroke,
    Settled,
}

/// A text field wired to a handler on the view that holds it.
pub fn field<V: 'static>(
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<V>,
    on: impl Fn(&mut V, String, Typed, &mut Window, &mut Context<V>) + 'static,
) -> Entity<TextInput> {
    let input = cx.new(|cx| TextInput::new(placeholder, cx));
    let on = Rc::new(on);
    let typed = on.clone();
    cx.subscribe_in(&input, window, move |this, input, event, window, cx| {
        let text = input.read(cx).text().to_string();
        match event {
            TextInputEvent::Changed => typed(this, text, Typed::Keystroke, window, cx),
            TextInputEvent::Submit => typed(this, text, Typed::Settled, window, cx),
            _ => {}
        }
    })
    .detach();
    let handle = input.read(cx).focus_handle(cx);
    let weak = input.downgrade();
    cx.on_blur(&handle, window, move |this, window, cx| {
        if let Some(input) = weak.upgrade() {
            let text = input.read(cx).text().to_string();
            on(this, text, Typed::Settled, window, cx);
        }
    })
    .detach();
    input
}

/// Put text into a field without it reporting the change back.
pub fn fill(input: &Entity<TextInput>, text: impl Into<String>, cx: &mut App) {
    let text = text.into();
    input.update(cx, |input, cx| {
        if input.text() != text {
            input.set_text(text, cx);
        }
    });
}

/// A file size the way people read one.
pub fn kilobytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} bytes")
    } else if bytes < 1024 * 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// `path` ending in `.wanted`. An ending that is already one of `known` is
/// swapped for it; any other ending is kept and the new one added after it,
/// so a document called "Budget 2.1" does not lose its ".1".
pub fn ending_with(path: &Path, wanted: &str, known: &[&str]) -> PathBuf {
    let ending = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
    match ending.as_deref() {
        Some(ending) if ending == wanted => path.to_path_buf(),
        Some(ending) if known.contains(&ending) => path.with_extension(wanted),
        _ => PathBuf::from(format!("{}.{wanted}", path.display())),
    }
}

// ------------------------------------------------------------------ About

/// One credited dependency: what it is called, its licence, and where it lives.
pub type Attribution = (&'static str, &'static str, &'static str);

/// A heading and the dependencies credited under it.
pub type AttributionGroup = (&'static str, &'static [Attribution]);

/// Put the attributions up (`true`) or take them down.
pub type ShowAttributions = Rc<dyn Fn(bool, &mut App)>;

/// What the About page shows beyond what the shell knows itself, and what
/// its three buttons do.
pub struct About {
    /// The pill beside the version: what kind of document this is for.
    pub kind: &'static str,
    /// The rows between the version and the copyright: the file format and
    /// what else opens.
    pub formats: Vec<(String, String)>,
    /// A version the person asked not to be offered, or empty.
    pub skipped: String,
    /// What the application uses, grouped by what each thing does there.
    pub attributions: &'static [AttributionGroup],
    /// Whether the attributions are up.
    pub show_attributions: bool,
    /// Put the attributions up, or take them down.
    pub on_attributions: ShowAttributions,
    /// Support development.
    pub on_support: Box<dyn Fn(&mut App)>,
    /// Check for updates.
    pub on_updates: Box<dyn Fn(&mut App)>,
}

/// The About page: the brand, the version, who made it, the details, and
/// the ways on to the attributions, the support page and an update check.
pub fn about_page(about: About, cx: &App) -> AnyElement {
    let c = *cx.colours();
    let About { kind, formats, skipped, attributions, show_attributions, on_attributions, on_support, on_updates } =
        about;
    let identity = crate::identity::get();
    let year = chrono::Local::now().year();
    let (logo_w, logo_h) = crate::brand::LOGO_VIEWBOX;
    let version = identity.version;

    let mut rows: Vec<(String, String)> =
        vec![("Product".into(), identity.name.to_string()), ("Version".into(), format!("v{version}"))];
    rows.extend(formats);
    rows.push(("\u{00a9}".into(), format!("{year} Alterion. All rights reserved.")));
    // Beside the version that is running, since the pair is the whole
    // story: this is what you have, and that is the one you asked not to
    // be offered.
    if !skipped.is_empty() {
        rows.push(("Skipped".into(), format!("v{skipped}, cleared in Options under General")));
    }

    let pill = |text: String, accent: bool| {
        div()
            .px(px(12.0))
            .py(px(3.0))
            .border_1()
            .border_color(if accent { c.accent_line } else { c.line })
            .when(accent, |p| p.bg(c.accent_dim))
            .rounded(px(999.0))
            .text_size(px(11.0))
            .text_color(if accent { c.accent_bright } else { c.ink_soft })
            .child(text)
    };
    let action = |id: &'static str, glyph: &'static str, label: &'static str, run: Box<dyn Fn(&mut App)>| {
        div()
            .id(id)
            .mt(px(24.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_1()
            .border_color(c.accent_line)
            .rounded(px(9.0))
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.accent_bright)
            .hover(move |s| s.bg(c.accent_dim).border_color(c.accent))
            .on_click(move |_, _, cx| run(cx))
            .child(crate::icons::icon(glyph, 15.0, cx).text_color(c.accent_bright))
            .child(label)
    };
    let open_attributions = on_attributions.clone();
    let attributions = show_attributions.then(|| {
        let close = on_attributions.clone();
        let foot = on_attributions.clone();
        crate::floating::modal(
            "attributions",
            "Open Source Attributions",
            560.0,
            div()
                .children(attributions.iter().map(|(heading, items)| {
                    div()
                        .mb(px(18.0))
                        .child(div().mb(px(8.0)).text_size(px(12.0)).text_color(c.accent).child(*heading))
                        .children(items.iter().map(|(name, license, url)| {
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(12.0))
                                .py(px(6.0))
                                .border_b_1()
                                .border_color(c.line_soft)
                                .text_size(px(12.0))
                                .child(div().w(px(130.0)).flex_none().text_color(c.ink).child(*name))
                                .child(
                                    div()
                                        .w(px(130.0))
                                        .flex_none()
                                        .text_size(px(11.0))
                                        .text_color(c.ink_soft)
                                        .child(*license),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_size(px(11.0))
                                        .text_color(c.ink_faint)
                                        .child(*url),
                                )
                        }))
                }))
                .child(div().flex().justify_end().child(Button::new("attr-close", "Close").primary().on_click(
                    move |_, _, cx| foot(false, cx),
                ))),
            move |_, cx| close(false, cx),
            cx,
        )
    });

    div()
        .flex()
        .justify_center()
        .pt(px(8.0))
        .pb(px(32.0))
        .child(
            div()
                .w_full()
                .max_w(px(620.0))
                .px(px(40.0))
                .pt(px(36.0))
                .pb(px(32.0))
                .bg(c.surface)
                .border_1()
                .border_color(c.line)
                .rounded(px(14.0))
                // ---- brand header ---------------------------------------
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(16.0))
                        .pb(px(26.0))
                        .border_b_1()
                        .border_color(c.line)
                        .child(
                            gpui::svg()
                                .path(crate::icons::LOGO)
                                .w(px(260.0))
                                .h(px(260.0 * (logo_h / logo_w) as f32))
                                .text_color(c.ink),
                        )
                        .child(
                            div()
                                .text_size(px(27.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.ink)
                                .child(identity.short),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .justify_center()
                                .gap(px(8.0))
                                .child(pill(format!("v{version}"), true))
                                .child(pill(kind.to_string(), false)),
                        )
                        // Who made it, in the same quiet ink as the rest
                        // of the page's secondary text so it reads as a
                        // credit rather than a heading.
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(c.ink_soft)
                                .child("Developed by Chace Berry"),
                        ),
                )
                // ---- details --------------------------------------------
                .child(div().mt(px(22.0)).children(rows.into_iter().map(|(k, v)| {
                    div()
                        .flex()
                        .justify_between()
                        .gap(px(16.0))
                        .py(px(9.0))
                        .border_b_1()
                        .border_color(c.line_soft)
                        .text_size(px(12.5))
                        .child(div().text_color(c.ink_soft).child(k))
                        .child(div().min_w_0().text_color(c.ink).text_right().child(v))
                })))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(px(10.0))
                        .child(action(
                            "about-attr",
                            "package-mono",
                            "Open Source Attributions",
                            Box::new(move |cx| open_attributions(true, cx)),
                        ))
                        // Reachable on purpose, rather than only when the
                        // application happens to raise it after an update.
                        .child(action(
                            "about-support",
                            "support",
                            "Support development",
                            on_support,
                        ))
                        .child(action(
                            "about-updates",
                            "sync",
                            "Check for updates",
                            on_updates,
                        )),
                ),
        )
        .children(attributions)
        .into_any_element()
}
