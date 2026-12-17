//! The dialog frame: a modal with a title, a padded body and a button row
//! along the bottom, Enter, Escape and Tab answered the way a dialog answers
//! them, and the small pieces every form is built from.
//!
//! Which dialogs there are, and what their fields do, is the application's.

use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, IntoElement, KeyDownEvent, SharedString, Window, div,
    prelude::*, px,
};

use crate::controls::TextInput;
use crate::theme::{ActiveTheme, Colours, text};

/// One dialog's shape: what it is called, how wide it is, its form, and its
/// buttons.
pub struct Shape {
    pub title: SharedString,
    pub width: f32,
    pub body: AnyElement,
    pub foot: Vec<AnyElement>,
}

impl Shape {
    pub fn new(title: impl Into<SharedString>, width: f32, body: impl IntoElement) -> Self {
        Self { title: title.into(), width, body: body.into_any_element(), foot: Vec::new() }
    }

    /// A button along the bottom, after the ones already there.
    pub fn foot(mut self, button: impl IntoElement) -> Self {
        self.foot.push(button.into_any_element());
        self
    }

    /// The gap that pushes the buttons after it to the right.
    pub fn spacer(mut self) -> Self {
        self.foot.push(div().flex_1().into_any_element());
        self
    }
}

/// What a dialog does with the keys that answer it.
pub struct Answers<V: 'static> {
    /// Escape, or the Cancel action.
    pub dismiss: fn(&mut V, &mut Window, &mut Context<V>),
    /// Enter, with no modifier held.
    pub confirm: fn(&mut V, &mut Window, &mut Context<V>),
    /// Tab, forwards, or backwards with Shift.
    pub tab: fn(&mut V, bool, &mut Window, &mut Context<V>),
}

/// The modal a dialog is drawn in. `focus` is the dialog's own focus, which
/// holds the keyboard when no field does; `close` runs when the modal is
/// dismissed from outside it.
pub fn frame<V: 'static>(
    shape: Shape,
    focus: &FocusHandle,
    answers: Answers<V>,
    close: impl Fn(&mut Window, &mut App) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let c = *cx.colours();
    let Shape { title, width, body, foot } = shape;
    let Answers { dismiss, confirm, tab } = answers;
    let content = div()
        .id("dialog-content")
        .track_focus(focus)
        .on_action(cx.listener(move |this, _: &crate::keymap::Cancel, window, cx| dismiss(this, window, cx)))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            let keys = &event.keystroke;
            let plain = !(keys.modifiers.control || keys.modifiers.alt || keys.modifiers.platform);
            match keys.key.as_str() {
                "enter" if plain => {
                    confirm(this, window, cx);
                    cx.stop_propagation();
                }
                "tab" if plain => {
                    tab(this, keys.modifiers.shift, window, cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
        }))
        // The modal pads its body; the button row runs edge to edge, so
        // the padding is taken back here and given to the body alone.
        .m(px(-16.0))
        .flex()
        .flex_col()
        .text_size(px(text::BODY))
        .text_color(c.ink)
        .child(div().p(px(16.0)).child(body))
        .when(!foot.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(14.0))
                    .py(px(11.0))
                    .border_t_1()
                    .border_color(c.line)
                    .bg(c.surface_2)
                    .children(foot),
            )
        });
    crate::floating::modal("dialog", title, width, content, close, cx).into_any_element()
}

// ------------------------------------------------------------- helpers

/// A form row: its label in a fixed column, then whatever is added to it.
pub fn form_row(label: &'static str, c: Colours) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .mb(px(11.0))
        .child(div().w(px(132.0)).flex_none().text_color(c.ink_soft).child(label))
}

/// A text input that takes the rest of its row.
pub fn grow(input: Entity<TextInput>) -> Div {
    div().flex_1().min_w_0().child(input)
}

pub fn hint(value: impl Into<SharedString>, c: Colours) -> Div {
    div().mt(px(10.0)).text_size(px(11.0)).line_height(px(16.5)).text_color(c.ink_soft).child(value.into())
}

/// What was wrong with what was typed.
pub fn problem(value: impl Into<SharedString>, c: Colours) -> Div {
    div().mt(px(2.0)).mb(px(6.0)).text_size(px(11.5)).text_color(c.danger).child(value.into())
}

/// A key 168 wide and a value that may be long and unbroken.
pub fn sync_row(
    key: &'static str,
    value: String,
    ink: Option<gpui::Hsla>,
    font: Option<SharedString>,
    c: Colours,
) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(12.0))
        .py(px(5.0))
        .border_b_1()
        .border_color(c.line_soft)
        .text_size(px(12.0))
        .child(div().w(px(168.0)).flex_none().text_color(c.ink_soft).child(key))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .line_height(px(18.0))
                .text_color(ink.unwrap_or(c.ink))
                .when_some(font, |d, font| d.font_family(font).text_size(px(11.0)))
                .child(value),
        )
}

/// The box of a tick box row.
pub fn tick(on: bool, c: Colours, cx: &App) -> Div {
    div()
        .size(px(12.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(2.0))
        .border_1()
        .border_color(if on { c.accent } else { c.ink_faint })
        .when(on, |b| b.bg(c.accent).child(crate::icons::icon("check", 9.0, cx).text_color(c.on_accent)))
}

