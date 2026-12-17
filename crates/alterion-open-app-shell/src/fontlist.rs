//! The font family box and the list it drops, the way Word draws them.
//!
//! One row per family, never one per weight or style file, each family's name
//! drawn in that family so the list is its own preview. Sections as Word has
//! them: the theme's fonts where the file has a theme, the families picked
//! lately, then every family the machine has. Typing filters, the arrow keys
//! move, Enter applies, Escape puts back what was there.
//!
//! The list was a narrow column of every name the system reported, which
//! meant every family once for each of its weights, cut off a third of the
//! way through and drawn in the interface font, so it could not tell two
//! families apart by anything but a name nobody could read in full.
//!
//! Kept the same in every Alterion application, since it is headed for a
//! shared crate.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, Focusable, FontWeight, MouseButton, ScrollStrategy,
    SharedString, UniformListScrollHandle, WeakEntity, Window, anchored, deferred, div,
    prelude::*, px, relative,
};

use crate::controls::{Direction, Scrollbar, TextInput, TextInputEvent, fuzzy_matches};
use crate::theme::{ActiveTheme, text};

/// How many families Recently Used keeps.
pub const RECENT_LIMIT: usize = 5;
/// How wide the list is: room for the longest family names a machine
/// usually has, so none is cut off part way through a word.
const LIST_WIDTH: f32 = 300.0;
/// Every row's height, heading or family. The list is virtualised and
/// measures one row for all of them.
const ROW: f32 = 26.0;
/// How many rows show before the list scrolls.
const VISIBLE_ROWS: usize = 14;

/// A family the file's theme names, and what the theme uses it for
/// ("Headings", "Body").
pub type ThemeFont = (String, &'static str);

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// A section's title. Not something to pick.
    Heading(&'static str),
    /// A family, with what the theme uses it for when it is one of the
    /// theme's.
    Family { name: String, role: Option<&'static str> },
}

impl Row {
    fn family(&self) -> Option<&str> {
        match self {
            Row::Family { name, .. } => Some(name),
            Row::Heading(_) => None,
        }
    }
}

/// The lines of the list.
///
/// With nothing typed: Theme Fonts when the file has a theme, Recently Used
/// when anything has been picked, then All Fonts. A family can be in more than
/// one section, as in Word. With something typed, only the families that
/// match, once each and without the sections, since a filtered list is
/// already short and repeating a match under three headings only pushes the
/// rest out of sight.
pub fn rows(theme: &[ThemeFont], recent: &[String], all: &[String], query: &str) -> Vec<Row> {
    let family = |name: &String, role: Option<&'static str>| Row::Family { name: name.clone(), role };
    let query = query.trim();
    if !query.is_empty() {
        return all
            .iter()
            .filter(|name| fuzzy_matches(name, query))
            .map(|name| family(name, None))
            .collect();
    }
    let mut rows = Vec::new();
    if !theme.is_empty() {
        rows.push(Row::Heading("Theme Fonts"));
        rows.extend(theme.iter().map(|(name, role)| family(name, Some(*role))));
    }
    if !recent.is_empty() {
        rows.push(Row::Heading("Recently Used"));
        rows.extend(recent.iter().take(RECENT_LIMIT).map(|name| family(name, None)));
    }
    rows.push(Row::Heading("All Fonts"));
    rows.extend(all.iter().map(|name| family(name, None)));
    rows
}

/// Put a family at the front of the recently used list.
///
/// Once each, whatever case it was typed in, and no more than
/// [`RECENT_LIMIT`] of them.
pub fn remember(recent: &mut Vec<String>, family: &str) {
    let family = family.trim();
    if family.is_empty() {
        return;
    }
    recent.retain(|name| !name.eq_ignore_ascii_case(family));
    recent.insert(0, family.to_string());
    recent.truncate(RECENT_LIMIT);
}

/// The row a family is on, for the highlight when the list opens. The last
/// one, which is its place in All Fonts: that is where the families around it
/// are the ones beside it in the alphabet.
fn row_of(rows: &[Row], family: &str) -> Option<usize> {
    rows.iter()
        .rposition(|row| row.family().is_some_and(|name| name.eq_ignore_ascii_case(family)))
}

/// The family an arrow key moves to, past headings. At either end it stays
/// where it is rather than wrapping, as Word's does.
fn step(rows: &[Row], from: Option<usize>, down: bool) -> Option<usize> {
    let pickable = |at: &usize| rows[*at].family().is_some();
    match (from, down) {
        (None, true) => (0..rows.len()).find(pickable),
        (None, false) => (0..rows.len()).rev().find(pickable),
        (Some(at), true) => (at + 1..rows.len()).find(pickable).or(Some(at)),
        (Some(at), false) => (0..at).rev().find(pickable).or(Some(at)),
    }
}

/// Reads something a font box shows from the work.
type Reader<T> = Box<dyn Fn(&App) -> T>;
/// Applies a family to the work.
type Apply = Box<dyn Fn(&str, &mut App)>;

/// Where a font box's value and list come from, and what applying one does.
pub struct Sources {
    /// The family the box names while nobody is typing in it: the font where
    /// the caret or the selection is.
    pub current: Reader<String>,
    /// The theme's fonts. Empty where files have no theme.
    pub theme: Reader<Vec<ThemeFont>>,
    /// The families picked lately, the latest first.
    pub recent: Reader<Vec<String>>,
    /// Apply a family, typed or picked.
    pub pick: Apply,
}

/// The font family box: a field that can be typed in, with the list attached.
pub struct FontBox {
    input: Entity<TextInput>,
    /// The box's own width and height. The list is wider, and drops from the
    /// box's bottom left corner.
    size: (f32, f32),
    sources: Rc<Sources>,
    open: bool,
    /// What was last applied or shown, so leaving the box without typing
    /// anything does not apply the same family again, and so the list opens
    /// unfiltered on the family the box already names.
    applied: String,
    /// The row the arrow keys are on.
    highlight: Option<usize>,
    scroll: UniformListScrollHandle,
}

impl FontBox {
    pub fn new(size: (f32, f32), sources: Sources, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial = (sources.current)(cx);
        let input = cx.new(|cx| {
            // Bare: the box draws the border and the fill.
            let mut input = TextInput::new("Font", cx).bare();
            input.set_text(initial.clone(), cx);
            input
        });
        cx.subscribe_in(&input, window, |this, _, event, window, cx| this.event(*event, window, cx))
            .detach();
        let focus = input.read(cx).focus_handle(cx);
        // Leaving the box applies what is in it.
        cx.on_blur(&focus, window, |this, _, cx| this.apply(false, cx)).detach();
        Self {
            input,
            size,
            sources: Rc::new(sources),
            open: false,
            applied: initial,
            highlight: None,
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Whether the list is down, so a peeked ribbon does not go up under it.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// What the list is filtered by: what was typed, unless it is still the
    /// family the box was showing, in which case nothing was typed at all.
    fn query(&self, cx: &App) -> String {
        let typed = self.input.read(cx).text().trim();
        if typed.eq_ignore_ascii_case(&self.applied) { String::new() } else { typed.to_string() }
    }

    fn rows(&self, cx: &App) -> Vec<Row> {
        rows(
            &(self.sources.theme)(cx),
            &(self.sources.recent)(cx),
            crate::fonts::families(),
            &self.query(cx),
        )
    }

    /// Drop the list with the current family highlighted and in view.
    fn open_list(&mut self, cx: &mut Context<Self>) {
        self.open = true;
        let rows = self.rows(cx);
        self.highlight = row_of(&rows, &self.applied).or_else(|| step(&rows, None, true));
        if let Some(at) = self.highlight {
            self.scroll.scroll_to_item(at, ScrollStrategy::Center);
        }
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.highlight = None;
        cx.notify();
    }

    fn event(&mut self, event: TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TextInputEvent::Submit => {
                let rows = if self.open { self.rows(cx) } else { Vec::new() };
                let highlighted =
                    self.highlight.and_then(|at| rows.get(at)).and_then(Row::family).map(str::to_string);
                match highlighted {
                    Some(family) => self.choose(family, cx),
                    None => {
                        self.close(cx);
                        self.apply(true, cx);
                    }
                }
            }
            // Typing narrows the list, dropping it if it was up, with the
            // first match under the highlight so Enter takes it.
            TextInputEvent::Changed => {
                self.open = true;
                self.highlight = step(&self.rows(cx), None, true);
                self.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
            TextInputEvent::Cancel => {
                let was = self.applied.clone();
                self.input.update(cx, |input, cx| input.set_text(was, cx));
                self.close(cx);
                // Back to the work, so the next key is a shortcut again.
                window.blur(cx);
            }
            TextInputEvent::Leave(direction @ (Direction::Up | Direction::Down)) => {
                if !self.open {
                    self.open_list(cx);
                    return;
                }
                self.highlight = step(&self.rows(cx), self.highlight, direction == Direction::Down);
                if let Some(at) = self.highlight {
                    self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
                }
                cx.notify();
            }
            // Left and Right never leave this field, and a sheet's other ways
            // of submitting (Shift and Enter, Ctrl and Enter, Tab) mean
            // nothing more in a font box than leaving it does.
            _ => {}
        }
    }

    /// Apply what the box holds. Enter and a pick from the list always apply,
    /// since both are somebody asking for it; leaving the box applies only
    /// when something was typed. An empty box puts back what it showed.
    fn apply(&mut self, force: bool, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).text().trim().to_string();
        if typed.is_empty() {
            let was = self.applied.clone();
            self.input.update(cx, |input, cx| input.set_text(was, cx));
            return;
        }
        if !force && typed == self.applied {
            return;
        }
        self.applied = typed.clone();
        (self.sources.pick)(&typed, cx);
    }

    /// Put a family picked from the list into the box and apply it.
    fn choose(&mut self, family: String, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_text(family, cx));
        self.close(cx);
        self.apply(true, cx);
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = *cx.colours();
        let rows = Rc::new(self.rows(cx));
        let this = cx.entity().downgrade();
        let content = if rows.iter().all(|row| row.family().is_none()) {
            div()
                .px(px(10.0))
                .py(px(7.0))
                .text_color(c.ink_faint)
                .child("No match")
                .into_any_element()
        } else {
            let height = rows.len().min(VISIBLE_ROWS) as f32 * ROW;
            let (highlight, applied) = (self.highlight, self.applied.clone());
            let count = rows.len();
            let list = {
                let this = this.clone();
                crate::viewport::virtual_rows("font-list", count, move |index, _, cx| {
                    let lit = highlight == Some(index);
                    row_element(&rows[index], index, lit, &applied, this.clone(), cx)
                })
            }
            .track_scroll(&self.scroll)
            .h(px(height))
            .flex_1()
            .min_w_0();
            let bar = Scrollbar::vertical("font-list-bar", self.scroll.0.borrow().base_handle.clone());
            div()
                .flex()
                .child(list)
                .child(div().w(px(12.0)).h(px(height)).flex_none().child(bar))
                .into_any_element()
        };
        let panel = crate::theme::panel(cx)
            .occlude()
            .on_mouse_down_out(move |_, _, cx| {
                let _ = this.update(cx, |b, cx| b.close(cx));
            })
            // The list scrolls itself. Whatever is behind it must not scroll
            // as well.
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(div().w(px(LIST_WIDTH)).p(px(4.0)).child(content));
        // Under the box's left edge, laid out there and taken as the corner to
        // anchor to, rather than wherever on the caret the pointer was
        // pressed. Above menus as well as the ribbon, since a font box can sit
        // in a context menu's mini toolbar.
        div()
            .absolute()
            .left_0()
            .top(relative(1.0))
            .mt(px(2.0))
            .child(
                deferred(anchored().snap_to_window_with_margin(px(8.0)).child(panel))
                    .with_priority(crate::floating::layer::MENU + 1),
            )
            .into_any_element()
    }
}

/// One row of the list.
fn row_element(row: &Row, index: usize, lit: bool, applied: &str, owner: WeakEntity<FontBox>, cx: &mut App) -> AnyElement {
    let c = *cx.colours();
    let (name, role) = match row {
        Row::Family { name, role } => (name, role),
        Row::Heading(title) => {
            return div()
                .h(px(ROW))
                .flex()
                .items_end()
                .pb(px(4.0))
                .px(px(9.0))
                .text_size(px(text::SMALL))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.ink_soft)
                .child(*title)
                .into_any_element();
        }
    };
    let chosen = name.eq_ignore_ascii_case(applied);
    // A symbol font's letters are pictures, so its name is shown in the
    // interface font and marked, rather than as a row of shapes.
    let spells = crate::fonts::spells_its_name(name);
    let value = name.clone();
    div()
        .id(("font-row", index))
        .h(px(ROW))
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(9.0))
        .rounded(px(3.0))
        .text_color(if chosen { c.accent_bright } else { c.ink })
        .when(lit, |d| d.bg(c.accent_dim))
        .hover(move |s| s.bg(c.accent_dim))
        .child(div().w(px(12.0)).flex_none().when(chosen, |slot| {
            slot.child(crate::icons::icon("check", 12.0, cx).text_color(c.accent))
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(text::BODY + 1.0))
                .when(spells, |d| d.font_family(SharedString::from(name.clone())))
                .child(name.clone()),
        )
        .children(role.map(|role| {
            div().flex_none().text_size(px(text::SMALL)).text_color(c.ink_faint).child(format!("({role})"))
        }))
        .when(!spells, |d| {
            d.child(div().flex_none().text_size(px(text::SMALL)).text_color(c.ink_faint).child("Symbols"))
        })
        .on_click(move |_, _, cx| {
            let family = value.clone();
            let _ = owner.update(cx, |b, cx| b.choose(family, cx));
        })
        .into_any_element()
}

impl Render for FontBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = *cx.colours();
        let focus = self.input.read(cx).focus_handle(cx);
        let typing = focus.is_focused(window);
        // Follow the work while nobody is typing here, so the box names the
        // font where the selection is rather than the last one picked.
        if !typing {
            let now = (self.sources.current)(cx);
            if now != self.applied || self.input.read(cx).text() != now {
                self.applied = now.clone();
                self.input.update(cx, |input, cx| input.set_text(now, cx));
            }
        }

        let (width, height) = self.size;
        let was_open = self.open;
        let this = cx.entity().downgrade();
        let caret = div()
            .id("font-box-caret")
            .w(px(18.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .border_l_1()
            .border_color(c.line)
            .hover(move |s| s.bg(c.hover))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                let _ = this.update(cx, |b, cx| {
                    if was_open {
                        b.close(cx);
                    } else {
                        // Into the field, so the arrow keys and typing work on
                        // the list just dropped, with the name selected so the
                        // first key typed replaces it.
                        window.focus(&focus, cx);
                        b.input.update(cx, |input, cx| input.select_everything(cx));
                        b.open_list(cx);
                    }
                });
                cx.stop_propagation();
            })
            .child(crate::icons::icon("caret-down", 12.0, cx).text_color(c.ink_soft));
        let list = self.open.then(|| self.list(cx));

        div()
            .relative()
            .w(px(width))
            .h(px(height))
            .flex_none()
            .flex()
            .items_stretch()
            .border_1()
            .border_color(if typing { c.focus } else { c.line })
            .rounded(px(3.0))
            .bg(c.surface_3)
            .text_size(px(text::BODY))
            .child(div().flex_1().min_w_0().flex().items_center().child(self.input.clone()))
            .child(caret)
            .children(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    fn families(rows: &[Row]) -> Vec<&str> {
        rows.iter().filter_map(Row::family).collect()
    }

    fn headings(rows: &[Row]) -> Vec<&'static str> {
        rows.iter()
            .filter_map(|row| match row {
                Row::Heading(title) => Some(*title),
                Row::Family { .. } => None,
            })
            .collect()
    }

    #[test]
    fn the_sections_come_in_words_order() {
        let theme = vec![("Aptos Display".to_string(), "Headings"), ("Aptos".to_string(), "Body")];
        let rows = rows(&theme, &names(&["Fira Sans"]), &names(&["Cantarell", "Fira Sans"]), "");
        assert_eq!(headings(&rows), ["Theme Fonts", "Recently Used", "All Fonts"]);
        assert_eq!(families(&rows), ["Aptos Display", "Aptos", "Fira Sans", "Cantarell", "Fira Sans"]);
        assert_eq!(rows[1], Row::Family { name: "Aptos Display".into(), role: Some("Headings") });
    }

    #[test]
    fn a_section_with_nothing_in_it_is_left_out() {
        let rows = rows(&[], &[], &names(&["Cantarell"]), "");
        assert_eq!(headings(&rows), ["All Fonts"]);
    }

    #[test]
    fn typing_filters_to_the_matches_once_each() {
        let all = names(&["Cantarell", "Fira Sans", "Fira Sans Condensed", "Noto Serif"]);
        let rows = rows(&[], &names(&["Fira Sans"]), &all, "fira");
        assert!(headings(&rows).is_empty(), "a filtered list has no sections");
        assert_eq!(families(&rows), ["Fira Sans", "Fira Sans Condensed"]);
        assert!(families(&self::rows(&[], &[], &all, "zzz")).is_empty());
    }

    #[test]
    fn a_family_picked_again_moves_to_the_front_once() {
        let mut recent = names(&["Cantarell", "Fira Sans"]);
        remember(&mut recent, "fira sans");
        assert_eq!(recent, ["fira sans", "Cantarell"]);
        remember(&mut recent, "  ");
        assert_eq!(recent.len(), 2, "nothing typed is not a family");
    }

    #[test]
    fn recently_used_keeps_only_the_last_few() {
        let mut recent = Vec::new();
        for family in ["A", "B", "C", "D", "E", "F", "G"] {
            remember(&mut recent, family);
        }
        assert_eq!(recent, ["G", "F", "E", "D", "C"]);
        assert_eq!(recent.len(), RECENT_LIMIT);
    }

    #[test]
    fn the_arrow_keys_skip_headings_and_stop_at_the_ends() {
        let rows = rows(&[], &names(&["B"]), &names(&["A", "B"]), "");
        // Recently Used, B, All Fonts, A, B
        assert_eq!(step(&rows, None, true), Some(1));
        assert_eq!(step(&rows, Some(1), true), Some(3));
        assert_eq!(step(&rows, Some(3), false), Some(1));
        assert_eq!(step(&rows, Some(1), false), Some(1), "the top stays put");
        assert_eq!(step(&rows, Some(4), true), Some(4), "the bottom stays put");
        assert_eq!(step(&rows, None, false), Some(4));
    }

    #[test]
    fn the_list_opens_on_the_current_family_in_all_fonts() {
        let rows = rows(&[], &names(&["B"]), &names(&["A", "B"]), "");
        assert_eq!(row_of(&rows, "b"), Some(4));
        assert_eq!(row_of(&rows, "Missing"), None);
    }
}
