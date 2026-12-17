//! The pages shown before the workbook is: the licence, what changed, and the ask.
//!
//! Three separate things that share one rule, which is why they share a file:
//! each is shown at most once, for a reason that can be pointed at, and each
//! can be refused for good.
//!
//! ```text
//!   first run          ->  the licence, once, then never again
//!   version changed    ->  what changed, then the support page
//!   version unchanged  ->  nothing at all
//! ```
//!
//! A first run is deliberately not treated as an update. Somebody opening this
//! for the first time has not been given a new version of anything, so release
//! notes for a release they never had would be noise, and an ask for money
//! before they have opened a workbook would be worse than noise.
//!
//! The licence text is compiled in rather than read from disk. A licence that
//! can go missing at runtime is one the application can end up unable to show,
//! and "the file was not there" is not an answer to "what am I agreeing to".
//! The same goes for the changelog: release notes copied into Rust by hand
//! drift from the changelog people actually update, so there is one copy and
//! the section for the running version is cut out of it.

use gpui::{
    AnyElement, App, Context, Div, FontWeight, ScrollHandle, SharedString, Window, div, prelude::*, px,
};

use crate::controls::{Button, Scrollbar};
use crate::settings::CoreSettings as Settings;
use crate::theme::ActiveTheme;

/// The licence itself, verbatim. Not paraphrased, not summarised, not
/// rewritten: the text that governs is the text that is shown.
pub const LICENCE: &str = include_str!("../../../LICENSE");

/// The application's changelog, so release notes have one home rather than
/// two.
fn changelog() -> &'static str {
    crate::identity::get().changelog
}

/// The version this build is.
fn running() -> &'static str {
    crate::identity::get().version
}

// ------------------------------------------------------------ the ask
//
// FILL THESE IN BEFORE RELEASE.
//
// Every detail below starts as UNSET, and an option whose details are still
// UNSET is not drawn at all. That is the point: a dead link is merely
// embarrassing, but an account number that is not the right account number
// sends somebody's money to a stranger, so the failure has to be "the option
// was not offered" rather than "the option was wrong".

/// What an unfilled detail reads as. Compared against, never shown.
const UNSET: &str = "UNSET";

/// The Buy Me a Coffee page, opened in the system browser.
pub const COFFEE_URL: &str = "https://buymeacoffee.com/ChaceBerry";

/// The Ko-fi page, opened the same way.
pub const KOFI_URL: &str = "https://ko-fi.com/chaceberry";

/// Bank transfer details, in the order they are drawn.
pub const BANK_DETAILS: [(&str, &str); 5] = [
    ("Account name", UNSET),
    ("Bank", UNSET),
    ("Account number", UNSET),
    ("Branch code", UNSET),
    ("Reference", UNSET),
];

/// How many of the details above a transfer cannot be made without. Anything
/// after them is useful but optional, so a detail that does not apply to a
/// particular bank can be left unset without hiding the whole option.
const BANK_ESSENTIAL: usize = 3;

/// Whether a detail has been filled in.
fn is_set(value: &str) -> bool {
    !value.trim().is_empty() && value.trim() != UNSET
}

/// Whether there is a coffee link worth showing.
///
/// The scheme is checked as well as the value: `open_in_browser` hands the
/// string to the desktop, and a constant filled in as something other than a
/// web address should not be the thing that finds out what it does with it.
pub fn coffee_offered() -> bool {
    is_set(COFFEE_URL) && COFFEE_URL.starts_with("https://")
}

/// Whether there is a Ko-fi page to send anybody to. Judged the same way the
/// other link is: an address that is not a real one is not offered.
pub fn kofi_offered() -> bool {
    is_set(KOFI_URL) && KOFI_URL.starts_with("https://")
}

/// Whether there are enough bank details to pay into.
pub fn bank_offered() -> bool {
    BANK_DETAILS[..BANK_ESSENTIAL]
        .iter()
        .all(|(_, value)| is_set(value))
}

/// The bank rows that have actually been filled in.
pub fn bank_rows() -> Vec<(&'static str, &'static str)> {
    BANK_DETAILS
        .into_iter()
        .filter(|(_, value)| is_set(value))
        .collect()
}

// ------------------------------------------------------- what to show when

/// A page shown before the application is got on with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Greeting {
    /// The licence, on the very first run.
    Licence,
    /// What changed, after the version moved.
    PatchNotes,
    /// The two ways to help, both optional and both refusable.
    ///
    /// `after_update` says who raised it. When the application did, there is
    /// something to silence and the checkbox is offered; when somebody
    /// asked for it from About there is not, because nothing showed it to
    /// them uninvited.
    Support { after_update: bool },
}

/// Which pages this start owes the person in front of it.
///
/// Pure, and deliberately so: the rule about when each of these appears is the
/// whole feature, and a rule that can only be exercised by launching the
/// application is a rule nobody can check.
pub fn on_start(settings: &Settings, running: &str) -> Vec<Greeting> {
    let mut queue = Vec::new();

    // The record is the only thing suppressing the licence. Absent means it
    // has not been acknowledged, whatever else the file says.
    if !is_acknowledged(settings) {
        queue.push(Greeting::Licence);
    }

    // An empty last version is a first run, not an update. Nothing changed for
    // somebody who never had the previous release.
    let previous = settings.last_version.trim();
    if previous.is_empty() || previous == running.trim() {
        return queue;
    }

    // Nothing to show is not the same as choosing not to show it, but the
    // result is the same and an empty page is worse than no page.
    if settings.patch_notes && notes_for(running).is_some() {
        queue.push(Greeting::PatchNotes);
    }
    if settings.support_page {
        queue.push(Greeting::Support {
            after_update: true,
        });
    }
    queue
}

/// Whether the licence has been acknowledged at all.
pub fn is_acknowledged(settings: &Settings) -> bool {
    !settings.licence_acknowledged.trim().is_empty()
}

/// The changelog section for one version, or nothing if it has none.
///
/// Matched on the whole heading line rather than by searching for the version
/// string, so `1.0.0` never matches the section belonging to `1.0.0-beta`.
pub fn notes_for(version: &str) -> Option<&'static str> {
    let changelog = changelog();
    let heading = format!("## {}", version.trim());
    let mut body: Option<usize> = None;
    let mut offset = 0usize;

    for line in changelog.split_inclusive('\n') {
        let starts_here = offset;
        offset += line.len();
        match body {
            None if line.trim_end() == heading => body = Some(offset),
            // The next release's heading ends this one. `### ` is a subheading
            // within the section and does not, which the trailing space in the
            // pattern is what distinguishes.
            Some(from) if line.starts_with("## ") => {
                return Some(changelog[from..starts_here].trim()).filter(|text| !text.is_empty());
            }
            _ => {}
        }
    }

    body.map(|from| changelog[from..].trim())
        .filter(|text| !text.is_empty())
}

// ------------------------------------------------------ reading a section

/// One line of a changelog section, once its markup has been read.
///
/// Enough of Markdown to render the changelog and no more. A full parser would
/// be a dependency and a surface; what is here covers what the file actually
/// contains, and anything it does not understand falls through as plain text
/// rather than disappearing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Heading(String),
    /// A bullet. The bold lead-in the changelog opens most of them with is
    /// kept apart, since that phrase is the point of the bullet and the rest
    /// is the explanation.
    Bullet {
        lead: String,
        rest: String,
        nested: bool,
    },
    Text(String),
    Blank,
}

/// Strip the inline markup that would otherwise be read out loud as asterisks.
fn plain(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}

/// Split a bullet into its bold lead-in and the rest, when it has one.
fn lead_of(text: &str) -> (String, String) {
    let Some(rest) = text.strip_prefix("**") else {
        return (String::new(), plain(text));
    };
    match rest.split_once("**") {
        Some((lead, tail)) => (plain(lead), plain(tail.trim_start())),
        None => (String::new(), plain(text)),
    }
}

/// Read a changelog section into something that can be drawn.
pub fn read(section: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    for raw in section.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            lines.push(Line::Blank);
        } else if let Some(heading) = trimmed.strip_prefix("### ") {
            lines.push(Line::Heading(plain(heading)));
        } else if let Some(bullet) = trimmed.strip_prefix("- ") {
            let (lead, rest) = lead_of(bullet);
            // Indented in the source means indented on screen: the changelog
            // uses it for the detail under a point, and flattening it would
            // promote an aside to a point of its own.
            let nested = raw.starts_with("  ") && !raw.starts_with("- ");
            lines.push(Line::Bullet { lead, rest, nested });
        } else if matches!(lines.last(), Some(Line::Bullet { .. } | Line::Text(_))) {
            // A wrapped continuation of whatever came before, joined back on
            // rather than becoming a paragraph of its own.
            match lines.last_mut() {
                Some(Line::Bullet { rest, .. }) | Some(Line::Text(rest)) => {
                    rest.push(' ');
                    rest.push_str(&plain(trimmed));
                }
                _ => {}
            }
        } else {
            lines.push(Line::Text(plain(trimmed)));
        }
    }
    lines
}

// ------------------------------------------------------------ the pages

/// What the welcome asks of the application: which page is up, and what the
/// person's answers change. Implemented by the application on whatever it
/// keeps its state in.
pub trait WelcomeHost: Clone + 'static {
    /// The page at the front of the queue [`on_start`] made, if any.
    fn greeting(&self, cx: &App) -> Option<Greeting>;
    /// The licence was acknowledged: record it and move on.
    fn acknowledge_licence(&self, cx: &mut App);
    /// The page at the front was answered: move on.
    fn answered(&self, cx: &mut App);
    /// Whether patch notes are shown after an update.
    fn patch_notes(&self, cx: &App) -> bool;
    fn set_patch_notes(&self, on: bool, cx: &mut App);
    /// Whether the support page is offered after an update.
    fn support_page(&self, cx: &App) -> bool;
    fn set_support_page(&self, on: bool, cx: &mut App);
}

/// The page at the front of the application's greetings.
///
/// Its own scrim rather than the dialog one, because this is not a dialog: a
/// click beside it does not dismiss it, and nothing behind it is meant to be
/// reachable until it has been answered.
pub struct Welcome<H: WelcomeHost> {
    host: H,
    scroll: ScrollHandle,
    /// The greeting last drawn, so a new one starts scrolled to its top.
    showing: Option<Greeting>,
}

impl<H: WelcomeHost> Welcome<H> {
    pub fn new(host: H) -> Self {
        Self { host, scroll: ScrollHandle::new(), showing: None }
    }

    /// The header every one of these pages wears.
    fn head(title: impl Into<SharedString>, subtitle: &'static str, cx: &App) -> Div {
        let c = cx.colours();
        let (logo_w, logo_h) = crate::brand::LOGO_VIEWBOX;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(18.0))
            .px(px(26.0))
            .pt(px(22.0))
            .pb(px(18.0))
            .border_b_1()
            .border_color(c.line)
            .bg(c.surface_2)
            .child(
                gpui::svg()
                    .path(crate::icons::LOGO)
                    .flex_none()
                    .w(px(148.0))
                    .h(px(148.0 * (logo_h / logo_w) as f32))
                    .text_color(c.ink),
            )
            .child(
                div()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(17.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.ink)
                            .child(title.into()),
                    )
                    .child(
                        div()
                            .mt(px(4.0))
                            .text_size(px(12.5))
                            .line_height(px(18.75))
                            .text_color(c.ink_soft)
                            .child(subtitle),
                    ),
            )
    }

    /// `.welcome-lead`: the paragraph that opens a page.
    fn lead(text: impl Into<SharedString>, cx: &App) -> Div {
        div()
            .mb(px(16.0))
            .text_size(px(12.5))
            .line_height(px(20.6))
            .text_color(cx.colours().ink_soft)
            .child(text.into())
    }

    /// `.welcome-foot`: the bar along the bottom with the way on.
    fn foot(cx: &App) -> Div {
        let c = cx.colours();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.0))
            .px(px(26.0))
            .py(px(12.0))
            .border_t_1()
            .border_color(c.line)
            .bg(c.surface_2)
    }

    /// The licence, in full, once.
    ///
    /// The wording is careful on purpose. Apache-2.0 grants rights; it is not
    /// a contract under which the user gives any up, so there is nothing here
    /// to agree to and the button does not pretend otherwise.
    fn licence(&self, cx: &App) -> (Div, AnyElement, Div) {
        let c = cx.colours();
        let host = self.host.clone();
        (
            Self::head(crate::identity::get().name, "This software is provided under the Apache License 2.0.", cx),
            div()
                .child(Self::lead(
                    "The licence below grants you the right to use this software, change it, and pass it on. \
                     It states the conditions attached to doing those things. You are not signing anything \
                     and you are not giving up any rights of your own.",
                    cx,
                ))
                .child(
                    div()
                        .px(px(18.0))
                        .py(px(16.0))
                        .bg(c.surface_3)
                        .border_1()
                        .border_color(c.line)
                        .rounded(px(6.0))
                        .font_family(cx.theme().mono.clone())
                        .text_size(px(11.0))
                        .line_height(px(17.6))
                        .text_color(c.ink_soft)
                        .children(LICENCE.lines().map(|line| {
                            // An empty line still takes a line's height, or
                            // the licence's paragraphs run together.
                            div().min_h(px(17.6)).child(line.to_string())
                        })),
                )
                .into_any_element(),
            Self::foot(cx)
                .child(div().text_size(px(11.0)).text_color(c.ink_faint).child(format!("Version {}", running())))
                .child(div().flex_1())
                .child(
                    Button::new("licence-ok", "I understand")
                        .primary()
                        .on_click(move |_, _, cx| host.acknowledge_licence(cx)),
                ),
        )
    }

    /// What changed since the version this copy last ran as.
    fn notes(&self, cx: &App) -> (Div, AnyElement, Div) {
        let c = *cx.colours();
        let host = self.host.clone();
        let quiet = !host.patch_notes(cx);
        let lines = notes_for(running()).map(read).unwrap_or_default();
        let flip = host.clone();
        let mut first = true;
        let body = div().text_size(px(12.5)).line_height(px(20.6)).children(lines.into_iter().filter_map(|line| {
            let drawn = match line {
                Line::Heading(text) => div()
                    .when(!first, |d| d.mt(px(18.0)))
                    .mb(px(8.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.accent)
                    .child(text),
                Line::Bullet { lead, rest, nested } => div()
                    .flex()
                    .gap(px(9.0))
                    .mb(px(7.0))
                    .when(nested, |d| d.pl(px(20.0)))
                    .text_color(c.ink_soft)
                    .child(div().flex_none().text_color(c.accent).child("\u{2022}"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                gpui::StyledText::new(format!(
                                    "{}{}",
                                    if lead.is_empty() { String::new() } else { format!("{lead} ") },
                                    rest
                                ))
                                .with_highlights(if lead.is_empty() {
                                    Vec::new()
                                } else {
                                    vec![(
                                        0..lead.len(),
                                        gpui::HighlightStyle {
                                            color: Some(c.ink),
                                            font_weight: Some(FontWeight::SEMIBOLD),
                                            ..Default::default()
                                        },
                                    )]
                                }),
                            ),
                    ),
                Line::Text(text) => div().mb(px(10.0)).text_color(c.ink_soft).child(text),
                Line::Blank => return None,
            };
            first = false;
            Some(drawn)
        }));
        (
            Self::head(format!("What is new in {}", running()), "Everything that changed in this version.", cx),
            body.into_any_element(),
            Self::foot(cx)
                .child(crate::backstage::opt_check(
                    "notes-quiet",
                    "Don't show this again",
                    quiet,
                    move |_, cx| flip.set_patch_notes(quiet, cx),
                    cx,
                ))
                .child(div().flex_1())
                .child(
                    Button::new("notes-continue", "Continue")
                        .primary()
                        .on_click(move |_, _, cx| host.answered(cx)),
                ),
        )
    }

    /// Two ways to help, both optional, neither of which changes what the
    /// application does.
    ///
    /// Nothing here is a trial, a limit or a nag. There is no countdown on the
    /// dismissal, the dismissal is a button of the same size as everything
    /// else, and no copy on this page suggests that anything works better for
    /// somebody who gives than for somebody who does not, because nothing
    /// does.
    fn support(&self, after_update: bool, cx: &App) -> (Div, AnyElement, Div) {
        let c = *cx.colours();
        let host = self.host.clone();
        let quiet = !host.support_page(cx);
        let coffee = coffee_offered();
        let kofi = kofi_offered();
        let bank = bank_offered();
        let mono = cx.theme().mono.clone();

        let give = |glyph: &'static str, heading: &'static str, note: &'static str, cx: &App| {
            div()
                .mb(px(14.0))
                .px(px(18.0))
                .py(px(16.0))
                .bg(c.surface_3)
                .border_1()
                .border_color(c.line)
                .rounded(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.0))
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.ink)
                        .child(crate::icons::icon(glyph, 16.0, cx))
                        .child(heading),
                )
                .child(
                    div()
                        .mt(px(7.0))
                        .mb(px(12.0))
                        .text_size(px(11.5))
                        .line_height(px(17.8))
                        .text_color(c.ink_soft)
                        .child(note),
                )
        };
        // Quiet on failure: a machine with no browser handler is not
        // something to interrupt anyone with, and the address is on screen
        // anyway.
        let open = |id: &'static str, url: &'static str| {
            Button::new(id, format!("Open {url}")).on_click(move |_, _, _| {
                let _ = crate::net::open_in_browser(url);
            })
        };

        let rows = bank_rows();
        let count = rows.len();
        let body = div()
            .child(Self::lead(crate::identity::get().welcome, cx))
            .when(coffee, |d| {
                d.child(
                    give("support", "Buy Me a Coffee", "Opens in your browser. One off or recurring, whichever suits.", cx)
                        .child(open("give-coffee", COFFEE_URL)),
                )
            })
            .when(kofi, |d| {
                d.child(
                    give("report-costs", "Ko-fi", "Also opens in your browser. One off, or monthly if you would rather.", cx)
                        .child(open("give-kofi", KOFI_URL)),
                )
            })
            .when(bank, |d| {
                d.child(
                    give("cost-resource", "Bank transfer", "The details below are plain text. Select them, or use Copy.", cx)
                        .child(div().flex().flex_col().gap(px(2.0)).children(rows.into_iter().enumerate().map(
                            |(index, (label, value))| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.0))
                                    .py(px(5.0))
                                    .when(index + 1 < count, |r| r.border_b_1().border_color(c.line_soft))
                                    .text_size(px(12.0))
                                    .child(div().w(px(130.0)).flex_none().text_color(c.ink_soft).child(label))
                                    .child(div().flex_1().min_w_0().font_family(mono.clone()).text_color(c.ink).child(value))
                                    .child(
                                        Button::icon_only(("give-copy", index), "copy")
                                            .icon_size(14.0)
                                            .tooltip("Copy")
                                            .on_click(move |_, _, cx| crate::controls::copy_to_clipboard(value, cx)),
                                    )
                            },
                        ))),
                )
            })
            // Every detail is still a placeholder. Saying so beats an empty
            // panel, and it only ever reaches a build nobody has filled the
            // details into.
            .when(!coffee && !kofi && !bank, |d| {
                d.child(Self::lead(
                    "No donation details have been set for this build, so there is nothing to show here.",
                    cx,
                ))
            });

        let flip = host.clone();
        (
            Self::head("Supporting development", "Entirely optional, and nothing changes either way.", cx),
            body.into_any_element(),
            Self::foot(cx)
                .when(after_update, |f| {
                    f.child(crate::backstage::opt_check(
                        "support-quiet",
                        "Don't show this again",
                        quiet,
                        move |_, cx| flip.set_support_page(quiet, cx),
                        cx,
                    ))
                })
                .child(div().flex_1())
                .child(
                    Button::new("support-continue", if after_update { "Continue" } else { "Close" })
                        .primary()
                        .on_click(move |_, _, cx| host.answered(cx)),
                ),
        )
    }
}

impl<H: WelcomeHost> Render for Welcome<H> {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = *cx.colours();
        let Some(greeting) = self.host.greeting(cx) else {
            return div().into_any_element();
        };
        if self.showing != Some(greeting) {
            self.showing = Some(greeting);
            self.scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        }
        let (head, body, foot) = match greeting {
            Greeting::Licence => self.licence(cx),
            Greeting::PatchNotes => self.notes(cx),
            Greeting::Support { after_update } => self.support(after_update, cx),
        };

        // The old page had to rebuild itself whenever the window's width
        // changed, because its renderer kept line breaks from the old width.
        // gpui lays text out again every frame, so there is nothing to work
        // around here.
        div()
            .id("welcome-scrim")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(32.0))
            .bg(gpui::hsla(0.5, 0.33, 0.024, 0.86))
            // Not a dialog: a click beside it does not dismiss it, and nothing
            // behind it is reachable until it has been answered.
            .occlude()
            .on_mouse_down(gpui::MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w_full()
                    .max_w(px(760.0))
                    .max_h(gpui::relative(0.88))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .bg(c.surface)
                    .border_1()
                    .border_color(c.line)
                    .rounded(px(11.0))
                    .shadow(cx.theme().shadow())
                    .child(head)
                    // Sized by its content until the card reaches its
                    // ceiling, then shrunk and scrolled: the card is only as
                    // tall as the page needs.
                    .child(
                        div()
                            .flex_shrink(1.0)
                            .min_h_0()
                            .relative()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("welcome-body")
                                    .flex_shrink(1.0)
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.scroll)
                                    .px(px(26.0))
                                    .py(px(20.0))
                                    .child(body),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .right_0()
                                    .h_full()
                                    .child(Scrollbar::vertical("welcome-scrollbar", self.scroll.clone())),
                            ),
                    )
                    .child(foot),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A settings file as it stands after a given version has been run.
    fn after_running(version: &str) -> Settings {
        Settings {
            licence_acknowledged: running().into(),
            licence_acknowledged_at: "2026-08-18T09:14:00Z".into(),
            last_version: version.into(),
            ..Settings::default()
        }
    }

    #[test]
    fn the_licence_is_shown_on_a_first_run_and_not_afterwards() {
        let fresh = Settings::default();
        assert!(on_start(&fresh, running()).contains(&Greeting::Licence));

        let acknowledged = after_running(running());
        assert!(!on_start(&acknowledged, running()).contains(&Greeting::Licence));
    }

    #[test]
    fn a_first_run_is_not_treated_as_an_update() {
        // Nothing changed for somebody who never had the previous release, so
        // the licence is the only thing they are shown.
        assert_eq!(on_start(&Settings::default(), running()), vec![Greeting::Licence]);
    }

    #[test]
    fn patch_notes_appear_when_the_version_moved_and_not_when_it_did_not() {
        // The section has to exist for there to be anything to show, so the
        // running version's own notes are what this is checked against.
        assert!(notes_for(running()).is_some(), "the changelog has no section for {}", running());

        let updated = on_start(&after_running("0.0.1-nonesuch"), running());
        assert!(updated.contains(&Greeting::PatchNotes));

        let unchanged = on_start(&after_running(running()), running());
        assert!(!unchanged.contains(&Greeting::PatchNotes));
        assert!(unchanged.is_empty(), "an ordinary launch shows nothing at all");
    }

    #[test]
    fn the_support_page_appears_once_per_update_and_never_on_an_ordinary_launch() {
        let updated = on_start(&after_running("0.0.1-nonesuch"), running());
        assert!(updated.contains(&Greeting::Support { after_update: true }));

        // Once the version has been recorded, the same launch repeated shows
        // nothing. That recording is what makes it once per update rather than
        // once per start.
        let again = on_start(&after_running(running()), running());
        assert!(!again.contains(&Greeting::Support { after_update: true }));
    }

    #[test]
    fn each_dont_show_again_is_honoured_on_its_own() {
        let mut quiet_notes = after_running("0.0.1-nonesuch");
        quiet_notes.patch_notes = false;
        let queue = on_start(&quiet_notes, running());
        assert!(!queue.contains(&Greeting::PatchNotes));
        assert!(
            queue.contains(&Greeting::Support { after_update: true }),
            "silencing the notes must not silence the ask"
        );

        let mut quiet_support = after_running("0.0.1-nonesuch");
        quiet_support.support_page = false;
        let queue = on_start(&quiet_support, running());
        assert!(queue.contains(&Greeting::PatchNotes));
        assert!(
            !queue.contains(&Greeting::Support { after_update: true }),
            "silencing the ask must not silence the notes"
        );

        let mut quiet_both = after_running("0.0.1-nonesuch");
        quiet_both.patch_notes = false;
        quiet_both.support_page = false;
        assert!(on_start(&quiet_both, running()).is_empty());
    }

    #[test]
    fn the_licence_shipped_is_the_apache_licence_and_not_a_summary_of_one() {
        assert!(LICENCE.contains("Apache License"));
        assert!(LICENCE.contains("Version 2.0, January 2004"));
        assert!(LICENCE.contains("TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION"));
        // A paraphrase would be a fraction of the length of the real thing.
        assert!(LICENCE.len() > 10_000, "that is not the whole licence");
    }

    #[test]
    fn a_version_that_is_a_prefix_of_another_takes_its_own_section() {
        // "1.0.0" must not be handed the section belonging to "1.0.0-beta".
        assert!(notes_for("1.0.0").is_none());
        assert!(notes_for("1.0.0-beta").is_some());
    }

    #[test]
    fn a_section_stops_at_the_next_release() {
        let notes = notes_for("1.0.0-beta").expect("a section");
        assert!(!notes.contains("## 0.1.0-beta"), "it ran into the next release");
    }

    #[test]
    fn an_unknown_version_has_no_notes_rather_than_all_of_them() {
        assert!(notes_for("9.9.9").is_none());
        assert!(notes_for("").is_none());
    }

    #[test]
    fn a_section_reads_as_headings_and_bullets() {
        let lines = read("### Sorting a sheet\n\n- **A sort inside the sheet.** Every edit.\n  Wrapped on.\nplain words\n");
        assert_eq!(lines[0], Line::Heading("Sorting a sheet".into()));
        assert_eq!(lines[1], Line::Blank);
        match &lines[2] {
            Line::Bullet { lead, rest, .. } => {
                assert_eq!(lead, "A sort inside the sheet.");
                assert_eq!(rest, "Every edit. Wrapped on. plain words");
            }
            other => panic!("expected a bullet, got {other:?}"),
        }
    }

    #[test]
    fn markup_that_would_be_read_out_as_punctuation_is_stripped() {
        assert_eq!(plain("a **bold** and a `code` word"), "a bold and a code word");
    }

    #[test]
    fn an_option_whose_details_are_placeholders_is_not_offered() {
        // The whole reason the constants start as UNSET: an unfilled build
        // shows no option rather than a dead link or a wrong account number.
        assert!(!is_set(UNSET));
        assert!(!is_set("  "));
        assert!(is_set("https://example.test/coffee"));
    }

    #[test]
    fn a_coffee_link_that_is_not_a_web_address_is_not_offered() {
        // `open_in_browser` hands whatever it is given to the desktop, so the
        // check happens here rather than there.
        assert!(!coffee_offered() || COFFEE_URL.starts_with("https://"));
    }

    #[test]
    fn every_bank_detail_shown_has_actually_been_filled_in() {
        for (label, value) in bank_rows() {
            assert!(is_set(value), "{label} is still a placeholder");
        }
    }
}
