//! Shared form controls: the text input, buttons, checkbox, select, tooltip
//! and scrollbar every surface is built from.
//!
//! PORT: from dioxus-ref/src/controls.rs. The data types (`Choice`,
//! `MenuOption`), `fuzzy_matches` and its tests are carried over unchanged.
//! The components are new: under gpui there is no `<input>` and no
//! `<select>`, so the text input is a gpui element modelled on
//! `vendor/gpui/examples/input.rs`, and the dropdown is a button that opens a
//! menu through `floating::menu_below`.
//!
//! One place each. A view that wants a text field holds an
//! `Entity<TextInput>`; a view that wants a button builds a `Button`. Nothing
//! else in the crate should hand-roll either.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyView, App, Bounds, ClickEvent, ClipboardItem, Context, CursorStyle, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, ScrollHandle, ShapedLine, SharedString, Style,
    TextRun, UTF16Selection, UnderlineStyle, Window, actions, canvas, div, fill, point,
    prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme::{ActiveTheme, metrics, text};

// ---- data the old controls carried -----------------------------------------

#[derive(Clone, PartialEq)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

impl Choice {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }

    /// A choice whose stored value is the same as its label.
    pub fn plain(label: impl Into<String>) -> Self {
        let label = label.into();
        Self {
            value: label.clone(),
            label,
        }
    }
}

/// A dropdown entry that carries an icon, for ribbon menus.
#[derive(Clone, PartialEq)]
pub struct MenuOption {
    pub glyph: String,
    pub label: String,
    pub value: String,
    /// Ticked, for a row that switches something on and off: a Format menu
    /// showing whether a highlight is on.
    pub checked: bool,
}

impl MenuOption {
    pub fn new(glyph: &str, label: &str, value: &str) -> Self {
        Self {
            glyph: glyph.to_string(),
            label: label.to_string(),
            value: value.to_string(),
            checked: false,
        }
    }

    /// The same row, ticked when `on`.
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }

    /// A separator line rather than a command.
    pub fn separator() -> Self {
        Self {
            glyph: String::new(),
            label: String::new(),
            value: "-".into(),
            checked: false,
        }
    }
}

/// Put text on the clipboard.
///
/// gpui owns the clipboard, so this is one call; the old build needed a page
/// of JavaScript because WebView2 has no `navigator.clipboard` in a plain
/// context.
pub fn copy_to_clipboard(value: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(value.to_string()));
}

/// Whether a typed fragment matches a name, letters in order but not adjacent.
///
/// The font list holds whatever the machine has, which on a developer's
/// machine is several hundred families. Finding one by scrolling is not
/// finding it. Typing `tnr` should reach Times New Roman, and `dejavus` should
/// reach DejaVu Sans, which is what matching in order rather than as a
/// substring buys: the letters have to appear, in that order, and nothing says
/// they have to be next to each other.
///
/// Case is ignored, and so is anything that is not a letter or a digit, so a
/// space or a hyphen in either the query or the name is never the reason a
/// font cannot be found.
pub fn fuzzy_matches(name: &str, query: &str) -> bool {
    let mut wanted = query
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase());
    let mut next = match wanted.next() {
        None => return true, // nothing typed matches everything
        Some(c) => c,
    };
    for letter in name.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()) {
        if letter == next {
            match wanted.next() {
                None => return true,
                Some(c) => next = c,
            }
        }
    }
    false
}

// ---- the text input ---------------------------------------------------------

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        Enter,
        EnterBack,
        EnterEverywhere,
        Tab,
        TabBack,
        Cancel,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
    ]
);

/// The key context a text input declares. Its bindings are made in it, so
/// they win over the workspace's shortcuts while an input has the focus.
pub const TEXT_INPUT_CONTEXT: &str = "TextInput";

/// The editing keys, for `keymap::install` to register beside the shortcuts.
pub fn text_input_bindings() -> Vec<KeyBinding> {
    let c = Some(TEXT_INPUT_CONTEXT);
    // `secondary-` needs the OS to be known, which `KeyBinding::new` does
    // not ask; choosing the spelling here is the same decision made earlier.
    let (all, paste, copy, cut) = if cfg!(target_os = "macos") {
        ("cmd-a", "cmd-v", "cmd-c", "cmd-x")
    } else {
        ("ctrl-a", "ctrl-v", "ctrl-c", "ctrl-x")
    };
    vec![
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new(all, SelectAll, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("shift-home", SelectHome, c),
        KeyBinding::new("shift-end", SelectEnd, c),
        KeyBinding::new("enter", Enter, c),
        KeyBinding::new("shift-enter", EnterBack, c),
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" }, EnterEverywhere, c),
        KeyBinding::new("tab", Tab, c),
        KeyBinding::new("shift-tab", TabBack, c),
        KeyBinding::new("escape", Cancel, c),
        KeyBinding::new(paste, Paste, c),
        KeyBinding::new(copy, Copy, c),
        KeyBinding::new(cut, Cut, c),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, c),
    ]
}

/// What a text input tells whoever holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextInputEvent {
    /// The text changed, by typing, pasting, cutting or IME.
    Changed,
    /// Enter in a single-line input. A multi-line input inserts a line instead.
    Submit,
    /// Shift and Enter: submitted, and moving back rather than on.
    SubmitBack,
    /// Ctrl and Enter: submitted into everything selected, as a spreadsheet
    /// fills a range.
    SubmitEverywhere,
    /// Tab, or Shift and Tab when `back`. Most holders have no use for it; a
    /// cell editor commits and moves sideways.
    Tab { back: bool },
    /// Escape. What it means (revert, close the editor) is the holder's call.
    Cancel,
    /// Up or Down in a single-line input, which has nowhere to move the caret,
    /// and Left or Right too when the input is told the arrows leave it. A
    /// grid cell editor commits and moves the selection on these.
    Leave(Direction),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

/// An editable text field, single or multi-line.
///
/// Editing, selection by keyboard and mouse, the caret, the clipboard and
/// IME composition (marked text) all work. Not yet: soft wrapping (a long
/// line in a multi-line input runs on rather than wrapping), word-wise
/// movement, undo inside the field, and a blinking caret.
pub struct TextInput {
    focus_handle: FocusHandle,
    content: String,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    /// One shaped line per line of content, from the last paint.
    last_lines: Vec<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    last_line_height: Pixels,
    /// How far a single-line input is scrolled sideways, so the caret stays
    /// in view when the text is longer than the box.
    scroll_x: Pixels,
    is_selecting: bool,
    /// Enter inserts a line, Up and Down move between lines.
    multiline: bool,
    /// Left and Right leave the input rather than moving the caret, as a
    /// spreadsheet cell does while it is being typed over.
    arrows_leave: bool,
    /// Drawn without its own border, fill and vertical padding, for a field
    /// that sits inside a box which draws those itself (a combo box).
    bare: bool,
    /// Drawn with no box and no text style of its own, for an editor laid
    /// over a grid cell that already has both.
    overlay: bool,
    /// A password: drawn as one bullet per character, never put on the
    /// clipboard, and handed to the platform's input method masked.
    masked: bool,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    /// A single-line input.
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: String::new(),
            placeholder: placeholder.into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_lines: Vec::new(),
            last_bounds: None,
            last_line_height: px(16.0),
            scroll_x: px(0.0),
            is_selecting: false,
            multiline: false,
            arrows_leave: false,
            bare: false,
            overlay: false,
            masked: false,
        }
    }

    /// A password field: single line, drawn as one bullet per character.
    ///
    /// Copy and Cut do nothing in it, so the real text never reaches the
    /// clipboard; the input method's marked text is drawn masked as well; and
    /// the field never writes its text anywhere, the log included. The holder
    /// reads it with [`TextInput::text`] when it is needed and nowhere else.
    pub fn password(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self::new(placeholder, cx).masked()
    }

    /// Mask an input, as [`TextInput::password`] does. A masked input is
    /// single line whatever it was built as.
    pub fn masked(mut self) -> Self {
        self.masked = true;
        self.multiline = false;
        self
    }

    pub fn is_masked(&self) -> bool {
        self.masked
    }

    /// Leave the border, the fill and the vertical padding to the box this
    /// field sits in.
    ///
    /// A field drawn whole is 25 pixels tall: a line of text, three pixels
    /// above and below it and its own border. Put inside a 22 pixel combo box
    /// that is three pixels more than there is room for, so the text sat low
    /// and the field's own bottom edge was drawn across the box's. Bare, it is
    /// one line tall and the box centres it.
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    /// An input with no box and no text style of its own, for laying over
    /// something that has both, as a cell editor lies over its cell and
    /// takes the cell's font.
    pub fn overlay(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self { overlay: true, ..Self::new(placeholder, cx) }
    }

    /// A multi-line input: Enter inserts a line, Up and Down move between
    /// lines.
    pub fn multi_line(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            multiline: true,
            ..Self::new(placeholder, cx)
        }
    }

    /// Whether Left and Right leave the input. Up and Down always do in a
    /// single-line input.
    pub fn set_arrows_leave(&mut self, leave: bool) {
        self.arrows_leave = leave;
    }

    /// Where the caret is, as a byte offset into the text.
    pub fn caret(&self) -> usize {
        self.cursor_offset()
    }

    /// Put `text` in place of the bytes in `range`, and the caret after it.
    /// Does not emit `Changed`, for the same reason `set_text` does not.
    pub fn splice(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let start = range.start.min(self.content.len());
        let end = range.end.clamp(start, self.content.len());
        self.content = self.content[..start].to_owned() + text + &self.content[end..];
        let caret = start + text.len();
        self.selected_range = caret..caret;
        self.selection_reversed = false;
        self.marked_range = None;
        cx.notify();
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    /// Replace the whole text, with the caret at the end. Does not emit
    /// `Changed`: the holder already knows what it set.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.content = text.into();
        if !self.multiline {
            self.content = self.content.replace('\n', " ");
        }
        let end = self.content.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        cx.notify();
    }

    /// Select everything, which is how a cell editor opens.
    pub fn select_everything(&mut self, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        cx.notify();
    }

    // ---- actions ----

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.arrows_leave {
            cx.emit(TextInputEvent::Leave(Direction::Left));
            return;
        }
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.arrows_leave {
            cx.emit(TextInputEvent::Leave(Direction::Right));
            return;
        }
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            cx.emit(TextInputEvent::Leave(Direction::Up));
            return;
        }
        let to = self.vertical(self.cursor_offset(), -1);
        self.move_to(to, window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            cx.emit(TextInputEvent::Leave(Direction::Down));
            return;
        }
        let to = self.vertical(self.cursor_offset(), 1);
        self.move_to(to, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(self.cursor_offset(), -1);
        self.select_to(to, window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(self.cursor_offset(), 1);
        self.select_to(to, window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.line_start(self.cursor_offset());
        self.move_to(to, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.line_end(self.cursor_offset());
        self.move_to(to, window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.line_start(self.cursor_offset());
        self.select_to(to, window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.line_end(self.cursor_offset());
        self.select_to(to, window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                return;
            }
            self.select_to(prev, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                return;
            }
            self.select_to(next, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            self.replace_text_in_range(None, "\n", window, cx);
        } else {
            cx.emit(TextInputEvent::Submit);
        }
    }

    fn enter_back(&mut self, _: &EnterBack, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::SubmitBack);
    }

    fn enter_everywhere(&mut self, _: &EnterEverywhere, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::SubmitEverywhere);
    }

    fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Tab { back: false });
    }

    fn tab_back(&mut self, _: &TabBack, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Tab { back: true });
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Cancel);
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        // The browser only hands the clipboard over asynchronously, and only
        // after asking; the text lands a moment later where the caret is.
        #[cfg(target_family = "wasm")]
        {
            let read = cx.read_from_clipboard_async();
            let _ = window;
            cx.spawn_in(window, async move |this, cx| {
                let Ok(Some(item)) = read.await else { return };
                let Some(text) = item.text() else { return };
                let _ = this.update_in(cx, |this, window, cx| {
                    let text = if this.multiline { text } else { text.replace('\n', " ") };
                    this.replace_text_in_range(None, &text, window, cx);
                });
            })
            .detach();
            return;
        }
        #[cfg_attr(target_family = "wasm", allow(unreachable_code))]
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = if self.multiline { text } else { text.replace('\n', " ") };
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = clipboard_text(&self.content, &self.selected_range, self.masked) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// In a masked field this does nothing at all, rather than deleting the
    /// selection without putting it anywhere: a Cut that loses the text would
    /// be worse than one that is refused.
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = clipboard_text(&self.content, &self.selected_range, self.masked) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting = true;
        window.focus(&self.focus_handle, cx);
        if event.modifiers.shift {
            self.select_to(self.index_for_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_position(event.position), window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_position(event.position), window, cx);
        }
    }

    // ---- positions ----

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    /// Where each line of the content starts, in bytes.
    fn line_starts(&self) -> Vec<usize> {
        line_starts(&self.content)
    }

    /// Which line an offset is on, and where that line starts.
    fn line_of(&self, offset: usize) -> (usize, usize) {
        let starts = self.line_starts();
        let line = starts.partition_point(|&start| start <= offset).saturating_sub(1);
        (line, starts[line])
    }

    fn line_start(&self, offset: usize) -> usize {
        self.line_of(offset).1
    }

    fn line_end(&self, offset: usize) -> usize {
        self.content[offset..]
            .find('\n')
            .map_or(self.content.len(), |at| offset + at)
    }

    /// The offset a line above or below, at the same x as far as it goes.
    fn vertical(&self, offset: usize, step: isize) -> usize {
        let starts = self.line_starts();
        let (line, start) = self.line_of(offset);
        let target = line as isize + step;
        if target < 0 {
            return 0;
        }
        let target = target as usize;
        if target >= starts.len() {
            return self.content.len();
        }
        let x = self
            .last_lines
            .get(line)
            .map_or(px(0.0), |shaped| shaped.x_for_index(offset - start));
        let target_start = starts[target];
        let target_end = self.line_end(target_start);
        let within = self
            .last_lines
            .get(target)
            .map_or(0, |shaped| shaped.closest_index_for_x(x));
        (target_start + within).min(target_end)
    }

    fn index_for_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let Some(bounds) = self.last_bounds else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        let starts = self.line_starts();
        let line = ((position.y - bounds.top()) / self.last_line_height).floor() as usize;
        if line >= starts.len() {
            return self.content.len();
        }
        let within = self
            .last_lines
            .get(line)
            .map_or(0, |shaped| shaped.closest_index_for_x(position.x - bounds.left() + self.scroll_x));
        let within = from_shown(&self.content[starts[line]..], within, self.masked);
        (starts[line] + within).min(self.line_end(starts[line]))
    }

    /// The point an offset is drawn at, relative to the input's bounds.
    fn position_of(&self, offset: usize) -> Point<Pixels> {
        let (line, start) = self.line_of(offset);
        let within = to_shown(&self.content[start..], offset - start, self.masked);
        let x = self
            .last_lines
            .get(line)
            .map_or(px(0.0), |shaped| shaped.x_for_index(within));
        point(x - self.scroll_x, self.last_line_height * line as f32)
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }
}

/// The character a masked input draws in place of each one it holds.
const BULLET: char = '\u{2022}';

/// What a masked input draws for `text`: one bullet per character.
fn mask(text: &str) -> String {
    text.chars().map(|_| BULLET).collect()
}

/// Where byte `offset` of `text` falls in what is drawn for it.
fn to_shown(text: &str, offset: usize, masked: bool) -> usize {
    if !masked {
        return offset;
    }
    text[..offset.min(text.len())].chars().count() * BULLET.len_utf8()
}

/// The byte of `text` that position `shown` in what is drawn stands for.
fn from_shown(text: &str, shown: usize, masked: bool) -> usize {
    if !masked {
        return shown;
    }
    let characters = shown / BULLET.len_utf8();
    text.char_indices().nth(characters).map_or(text.len(), |(at, _)| at)
}

/// What Copy and Cut put on the clipboard: the selection, unless there is
/// none or the input is masked.
fn clipboard_text(text: &str, selected: &Range<usize>, masked: bool) -> Option<String> {
    (!masked && !selected.is_empty()).then(|| text[selected.clone()].to_string())
}

/// Where each line of some text starts, in bytes. Never empty: empty text is
/// one empty line.
fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect()
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        let text = &self.content[range];
        Some(if self.masked { mask(text) } else { text.to_string() })
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let new_text = if self.multiline { new_text.to_string() } else { new_text.replace('\n', " ") };

        self.content = self.content[0..range.start].to_owned() + &new_text + &self.content[range.end..];
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(TextInputEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content = self.content[0..range.start].to_owned() + new_text + &self.content[range.end..];
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(TextInputEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let start = self.position_of(range.start);
        let end = self.position_of(range.end);
        Some(Bounds::from_corners(
            point(bounds.left() + start.x, bounds.top() + start.y),
            point(bounds.left() + end.x.max(start.x), bounds.top() + start.y + self.last_line_height),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx).into_iter().collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let index = self.index_for_position(point);
        Some(self.offset_to_utf16(index))
    }
}

/// The element that shapes and paints a `TextInput`'s text.
struct TextElement {
    input: Entity<TextInput>,
}

struct TextPrepaint {
    lines: Vec<ShapedLine>,
    line_height: Pixels,
    scroll_x: Pixels,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = TextPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let input = self.input.read(cx);
        let lines = if input.multiline { line_starts(&input.content).len() } else { 1 };
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = (window.line_height() * lines as f32).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let colours = *cx.colours();
        let input = self.input.read(cx);
        let content = input.content.clone();
        // Everything below works in the coordinates of what is drawn. They
        // are the content's own unless the input is masked, when each
        // character is one bullet.
        let shown = |offset: usize| to_shown(&content, offset, input.masked);
        let selected_range = shown(input.selected_range.start)..shown(input.selected_range.end);
        let cursor = shown(input.cursor_offset());
        let marked = input.marked_range.clone().map(|range| shown(range.start)..shown(range.end));
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();

        let (display, colour) = if content.is_empty() {
            (input.placeholder.to_string(), colours.ink_faint)
        } else if input.masked {
            (mask(&content), style.color)
        } else {
            (content.clone(), style.color)
        };
        let starts = line_starts(&display);
        let mut lines = Vec::with_capacity(starts.len());
        for (index, &start) in starts.iter().enumerate() {
            let end = starts.get(index + 1).map_or(display.len(), |next| next - 1);
            let text = display[start..end].to_string();
            let run = TextRun {
                len: text.len(),
                font: style.font(),
                color: colour,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            // The part of this line that is IME composition, underlined.
            let runs = match marked.as_ref().filter(|_| !content.is_empty()) {
                Some(marked) if marked.start < end && marked.end > start => {
                    let from = marked.start.max(start) - start;
                    let to = marked.end.min(end) - start;
                    vec![
                        TextRun { len: from, ..run.clone() },
                        TextRun {
                            len: to - from,
                            underline: Some(UnderlineStyle {
                                color: Some(run.color),
                                thickness: px(1.0),
                                wavy: false,
                            }),
                            ..run.clone()
                        },
                        TextRun { len: text.len() - to, ..run },
                    ]
                    .into_iter()
                    .filter(|run| run.len > 0)
                    .collect()
                }
                _ => vec![run],
            };
            lines.push(window.text_system().shape_line(text.into(), font_size, &runs, None));
        }

        let position = |offset: usize, lines: &[ShapedLine]| {
            let line = starts.partition_point(|&s| s <= offset).saturating_sub(1);
            let x = lines.get(line).map_or(px(0.0), |l| l.x_for_index(offset - starts[line]));
            (x, line_height * line as f32)
        };

        // Keep the caret in view in a single-line input.
        let mut scroll_x = input.scroll_x;
        if !input.multiline && !content.is_empty() {
            let (caret_x, _) = position(cursor, &lines);
            let width = bounds.size.width - px(2.0);
            if caret_x - scroll_x > width {
                scroll_x = caret_x - width;
            } else if caret_x < scroll_x {
                scroll_x = caret_x;
            }
        } else {
            scroll_x = px(0.0);
        }

        let mut selections = Vec::new();
        let mut caret = None;
        if content.is_empty() {
            caret = Some(fill(
                Bounds::new(bounds.origin, size(px(1.5), line_height)),
                colours.accent_bright,
            ));
        } else if selected_range.is_empty() {
            let (x, y) = position(cursor, &lines);
            caret = Some(fill(
                Bounds::new(
                    point(bounds.left() + x - scroll_x, bounds.top() + y),
                    size(px(1.5), line_height),
                ),
                colours.accent_bright,
            ));
        } else {
            for (index, &start) in starts.iter().enumerate() {
                let end = starts.get(index + 1).map_or(display.len(), |next| next - 1);
                if selected_range.end < start || selected_range.start > end {
                    continue;
                }
                let from = selected_range.start.max(start) - start;
                let to = selected_range.end.min(end) - start;
                let line = &lines[index];
                let left = line.x_for_index(from);
                // A selection running past the end of a line shows a sliver
                // there, so a selected line break is visible.
                let mut right = line.x_for_index(to);
                if selected_range.end > end {
                    right += px(4.0);
                }
                let top = bounds.top() + line_height * index as f32;
                selections.push(fill(
                    Bounds::from_corners(
                        point(bounds.left() + left - scroll_x, top),
                        point(bounds.left() + right - scroll_x, top + line_height),
                    ),
                    colours.selection,
                ));
            }
        }

        TextPrepaint { lines, line_height, scroll_x, cursor: caret, selections }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.input.clone()), cx);
        let lines = std::mem::take(&mut prepaint.lines);
        let line_height = prepaint.line_height;
        let scroll_x = prepaint.scroll_x;
        let selections = std::mem::take(&mut prepaint.selections);
        let cursor = prepaint.cursor.take();
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for selection in selections {
                window.paint_quad(selection);
            }
            for (index, line) in lines.iter().enumerate() {
                let origin = point(
                    bounds.left() - scroll_x,
                    bounds.top() + line_height * index as f32,
                );
                let _ = line.paint(origin, line_height, gpui::TextAlign::Left, None, window, cx);
            }
            if focus_handle.is_focused(window)
                && let Some(cursor) = cursor
            {
                window.paint_quad(cursor);
            }
        });
        self.input.update(cx, |input, _cx| {
            input.last_lines = lines;
            input.last_bounds = Some(bounds);
            input.last_line_height = line_height;
            input.scroll_x = scroll_x;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colours = *cx.colours();
        let focused = self.focus_handle.is_focused(window);
        div()
            .key_context(TEXT_INPUT_CONTEXT)
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::enter_back))
            .on_action(cx.listener(Self::enter_everywhere))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::tab_back))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .w_full()
            .when(!self.overlay, |field| {
                field
                    .px(px(6.0))
                    .text_size(px(text::BODY))
                    .line_height(px(text::BODY + 5.0))
                    .text_color(colours.ink)
            })
            .when(!self.bare && !self.overlay, |field| {
                field
                    .py(px(3.0))
                    .bg(colours.surface_2)
                    .border_1()
                    .border_color(if focused { colours.focus } else { colours.line })
                    .rounded(px(metrics::RADIUS))
            })
            .when(self.overlay, |field| field.px(px(3.0)).h_full().flex().items_center())
            .overflow_hidden()
            .child(TextElement { input: cx.entity() })
    }
}

// ---- buttons ----------------------------------------------------------------

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// How a button is drawn. `.btn`, `.btn.primary`, `.btn.danger` and the
/// borderless ribbon and toolbar buttons of the old sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Normal,
    Primary,
    Danger,
    /// No border or fill until hovered: ribbon, toolbar and window buttons.
    Ghost,
}

/// A button: a label, an icon, or both.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    icon: Option<SharedString>,
    icon_size: f32,
    kind: ButtonKind,
    disabled: bool,
    selected: bool,
    tooltip: Option<SharedString>,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: Some(label.into()),
            icon: None,
            icon_size: 15.0,
            kind: ButtonKind::Normal,
            disabled: false,
            selected: false,
            tooltip: None,
            on_click: None,
        }
    }

    /// A button with only an icon, which should carry a tooltip saying what
    /// it does.
    pub fn icon_only(id: impl Into<ElementId>, icon: impl Into<SharedString>) -> Self {
        Self {
            label: None,
            icon: Some(icon.into()),
            kind: ButtonKind::Ghost,
            ..Self::new(id, "")
        }
    }

    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn icon_size(mut self, size: f32) -> Self {
        self.icon_size = size;
        self
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn primary(self) -> Self {
        self.kind(ButtonKind::Primary)
    }

    pub fn danger(self) -> Self {
        self.kind(ButtonKind::Danger)
    }

    pub fn ghost(self) -> Self {
        self.kind(ButtonKind::Ghost)
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Drawn as pressed in, for a toggle that is on.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = *cx.colours();
        let (bg, border, ink, hover_bg) = match self.kind {
            ButtonKind::Normal => (c.surface_3, c.line, c.ink, c.surface_4),
            ButtonKind::Primary => (c.accent, c.accent, c.on_accent, c.accent_bright),
            ButtonKind::Danger => (c.surface_3, c.danger, c.danger, c.danger_bg),
            ButtonKind::Ghost => (gpui::transparent_black(), gpui::transparent_black(), c.ink_soft, c.hover),
        };
        let bg = if self.selected { c.pressed } else { bg };
        let ghost = self.kind == ButtonKind::Ghost;
        let icon = self
            .icon
            .as_ref()
            .map(|name| crate::icons::icon(name, self.icon_size, cx))
            // On an accent fill a tinted or soft glyph vanishes, so a primary
            // button's icon takes the button's own ink, as its label does.
            .map(|icon| if self.kind == ButtonKind::Primary { icon.text_color(ink) } else { icon });
        let mut button = div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .when(!ghost, |b| b.px(px(16.0)).py(px(5.0)))
            .when(ghost && self.label.is_some(), |b| b.px(px(8.0)).py(px(3.0)))
            .when(ghost && self.label.is_none(), |b| b.p(px(4.0)))
            .bg(bg)
            .border_1()
            .border_color(border)
            .rounded(px(metrics::RADIUS))
            .text_size(px(text::BODY))
            .text_color(ink)
            .when(self.kind == ButtonKind::Primary, |b| b.font_weight(gpui::FontWeight::SEMIBOLD))
            .children(icon)
            .children(self.label.filter(|l| !l.is_empty()));
        if self.disabled {
            button = button.opacity(0.4);
        } else {
            button = button
                .hover(move |s| {
                    let s = s.bg(hover_bg);
                    if ghost { s } else { s.border_color(c.accent_line) }
                })
                .active(move |s| s.bg(c.pressed));
            if let Some(handler) = self.on_click {
                button = button.on_click(move |event, window, cx| handler(event, window, cx));
            }
        }
        if let Some(text) = self.tooltip {
            button = button.tooltip(Tooltip::text(text));
        }
        button
    }
}

// ---- checkbox ---------------------------------------------------------------

type ToggleHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// A box and a label; clicking either toggles it.
#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    checked: bool,
    label: Option<SharedString>,
    on_toggle: Option<ToggleHandler>,
}

impl Checkbox {
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self { id: id.into(), checked, label: None, on_toggle: None }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Called with the new value.
    pub fn on_toggle(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Checkbox {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = *cx.colours();
        let checked = self.checked;
        let mark = div()
            .size(px(14.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.0))
            .border_1()
            .border_color(if checked { c.accent } else { c.line })
            .bg(if checked { c.accent } else { c.surface_2 })
            .when(checked, |m| {
                m.child(crate::icons::icon("check", 11.0, cx).text_color(c.on_accent))
            });
        let mut row = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap(px(7.0))
            .text_size(px(text::BODY))
            .text_color(c.ink)
            .child(mark)
            .children(self.label.map(|label| div().min_w_0().child(label)));
        if let Some(handler) = self.on_toggle {
            row = row.on_click(move |_, window, cx| handler(!checked, window, cx));
        }
        row
    }
}

// ---- select -----------------------------------------------------------------

type ChoiceHandler = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// A dropdown: a button showing the current choice, opening a menu of the
/// rest. The open state is element state keyed by the id, so the holder only
/// has to know the value.
#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    value: String,
    options: Vec<Choice>,
    /// A fixed width, for a select that sits in a row of other controls.
    /// Without one it fills its container.
    width: Option<f32>,
    disabled: bool,
    on_change: Option<ChoiceHandler>,
}

impl Select {
    pub fn new(id: impl Into<ElementId>, value: impl Into<String>, options: Vec<Choice>) -> Self {
        Self { id: id.into(), value: value.into(), options, width: None, disabled: false, on_change: None }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// Shown faded, and does not open.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Called with the chosen `Choice::value`.
    pub fn on_change(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = *cx.colours();
        let open = window.use_keyed_state(self.id.clone(), cx, |_, _| false);
        let is_open = *open.read(cx);
        let label = self
            .options
            .iter()
            .find(|choice| choice.value == self.value)
            .map_or(self.value.clone(), |choice| choice.label.clone());

        let trigger_open = open.clone();
        let mut trigger = div()
            .id(self.id.clone())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .h(px(24.0))
            .px(px(8.0))
            .bg(c.surface_2)
            .border_1()
            .border_color(if is_open { c.focus } else { c.line })
            .rounded(px(metrics::RADIUS))
            .text_size(px(text::BODY))
            .text_color(c.ink)
            .map(|t| match self.width {
                Some(width) => t.w(px(width)),
                None => t.w_full(),
            })
            .child(div().flex_1().overflow_hidden().whitespace_nowrap().child(label))
            .child(crate::icons::icon("caret-down", 11.0, cx));
        if self.disabled {
            trigger = trigger.opacity(0.4);
        } else {
            trigger = trigger
                .hover(move |s| s.border_color(c.accent_line))
                .on_mouse_down(MouseButton::Left, move |_, _window, cx| {
                    trigger_open.update(cx, |open, cx| {
                        *open = !*open;
                        cx.notify();
                    });
                    cx.stop_propagation();
                });
        }

        let menu = is_open.then(|| {
            let close = open.clone();
            let items = self
                .options
                .iter()
                .map(|choice| {
                    let value = choice.value.clone();
                    let close = open.clone();
                    let on_change = self.on_change.clone();
                    crate::floating::MenuItem::new(choice.label.clone())
                        .checked(choice.value == self.value)
                        .on_click(move |window, cx| {
                            close.update(cx, |open, cx| {
                                *open = false;
                                cx.notify();
                            });
                            if let Some(handler) = &on_change {
                                handler(&value, window, cx);
                            }
                        })
                })
                .collect();
            crate::floating::menu_below(items, move |_, cx| {
                close.update(cx, |open, cx| {
                    *open = false;
                    cx.notify();
                })
            }, cx)
        });

        div().relative().child(trigger).children(menu)
    }
}

// ---- tooltip ----------------------------------------------------------------

/// A plain text tooltip, for `.tooltip(Tooltip::text("..."))` on any
/// interactive element.
pub struct Tooltip {
    text: SharedString,
}

impl Tooltip {
    pub fn text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
        let text = text.into();
        move |_, cx| cx.new(|_| Tooltip { text: text.clone() }).into()
    }
}

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = *cx.colours();
        div()
            .px(px(8.0))
            .py(px(4.0))
            .bg(c.surface_4)
            .border_1()
            .border_color(c.line)
            .rounded(px(metrics::RADIUS))
            .shadow(cx.theme().shadow())
            .text_size(px(text::SMALL))
            .text_color(c.ink)
            .child(self.text.clone())
    }
}

// ---- scrollbar --------------------------------------------------------------

/// The thickness of a scrollbar, as the old sheet drew it.
pub const SCROLLBAR: f32 = 13.0;

/// A vertical scrollbar for anything that scrolls with a `ScrollHandle`. The
/// table and the chart, the only things that scroll sideways, draw their own
/// rails (`viewport`), so this one only runs down.
///
/// gpui scrolls but draws no bar. Place this beside (or absolutely over the
/// edge of) the scrolling element and give it the same handle the element
/// tracks with `.track_scroll(&handle)`. The thumb can be dragged; the track
/// pages when clicked.
#[derive(IntoElement)]
pub struct Scrollbar {
    id: ElementId,
    handle: ScrollHandle,
}

impl Scrollbar {
    pub fn vertical(id: impl Into<ElementId>, handle: ScrollHandle) -> Self {
        Self { id: id.into(), handle }
    }
}

/// Where a scrollbar thumb sits on its track, as (start, length) in track
/// pixels. `None` when there is nothing to scroll.
pub fn thumb_span(track: f32, viewport: f32, max_offset: f32, scrolled: f32) -> Option<(f32, f32)> {
    if max_offset <= 0.5 || viewport <= 0.0 || track <= 0.0 {
        return None;
    }
    let content = viewport + max_offset;
    let length = (track * viewport / content).clamp(24.0_f32.min(track), track);
    let travel = track - length;
    let start = travel * (scrolled / max_offset).clamp(0.0, 1.0);
    Some((start, length))
}

impl RenderOnce for Scrollbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = *cx.colours();
        // Where a drag started: the pointer, and how far scrolled it was.
        let drag = window.use_keyed_state(self.id.clone(), cx, |_, _| None::<(f32, f32)>);
        let handle = self.handle.clone();
        let bar = canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let pick = move |p: Point<Pixels>| -> f32 { p.y.into() };
                let track: f32 = bounds.size.height.into();
                let viewport: f32 = handle.bounds().size.height.into();
                let max = pick(handle.max_offset());
                let scrolled = -pick(handle.offset());
                window.paint_quad(fill(bounds, c.bg));
                let Some((start, length)) = thumb_span(track, viewport, max, scrolled) else {
                    return;
                };
                let thumb = Bounds::new(
                    point(bounds.left() + px(3.0), bounds.top() + px(start)),
                    size(bounds.size.width - px(6.0), px(length)),
                );
                let dragging = drag.read(cx).is_some();
                let hovered = thumb.contains(&window.mouse_position());
                let colour = if dragging || hovered { c.ink_faint } else { c.line };
                window.paint_quad(gpui::quad(thumb, px(4.0), colour, px(0.0), gpui::transparent_black(), Default::default()));

                let set = {
                    let handle = handle.clone();
                    move |to: f32| {
                        let to = to.clamp(0.0, max);
                        let now = handle.offset();
                        handle.set_offset(point(now.x, px(-to)));
                    }
                };
                let travel = (track - length).max(1.0);
                {
                    let drag = drag.clone();
                    let set = set.clone();
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if !phase.bubble() || !bounds.contains(&event.position) {
                            return;
                        }
                        let at = pick(event.position) - pick(bounds.origin);
                        if thumb.contains(&event.position) {
                            drag.update(cx, |d, _| *d = Some((at, scrolled)));
                        } else {
                            // Page towards the click.
                            let page = viewport * 0.9;
                            set(if at < start { scrolled - page } else { scrolled + page });
                        }
                        window.refresh();
                        cx.stop_propagation();
                    });
                }
                {
                    let drag = drag.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, _, window, cx| {
                        if let Some((from, was)) = *drag.read(cx) {
                            let at = pick(event.position) - pick(bounds.origin);
                            set(was + (at - from) / travel * max);
                            window.refresh();
                        } else if bounds.contains(&event.position) {
                            window.refresh();
                        }
                    });
                }
                window.on_mouse_event(move |_: &MouseUpEvent, _, window, cx| {
                    if drag.read(cx).is_some() {
                        drag.update(cx, |d, _| *d = None);
                        window.refresh();
                    }
                });
            },
        );
        bar.w(px(SCROLLBAR)).h_full().flex_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_is_drawn_as_one_bullet_per_character() {
        assert_eq!(mask("hunter2"), "\u{2022}".repeat(7));
        // Characters, not bytes: an accented letter is one bullet, so the
        // length gives away no more than it has to.
        assert_eq!(mask("caf\u{e9}s"), "\u{2022}".repeat(5));
        assert_eq!(mask(""), "");
    }

    #[test]
    fn a_caret_in_a_password_lands_between_the_same_two_bullets() {
        let text = "a\u{e9}b";
        // After "a\u{e9}" is three bytes in, and two bullets in.
        assert_eq!(to_shown(text, 3, true), 2 * BULLET.len_utf8());
        assert_eq!(from_shown(text, 2 * BULLET.len_utf8(), true), 3);
        for offset in [0, 1, 3, 4] {
            assert_eq!(from_shown(text, to_shown(text, offset, true), true), offset);
        }
        // Unmasked, the coordinates are the content's own.
        assert_eq!(to_shown(text, 3, false), 3);
        assert_eq!(from_shown(text, 3, false), 3);
    }

    #[test]
    fn a_password_never_reaches_the_clipboard() {
        let all = 0..6;
        assert_eq!(clipboard_text("secret", &all, true), None);
        assert_eq!(clipboard_text("secret", &all, false).as_deref(), Some("secret"));
        assert_eq!(clipboard_text("secret", &(2..2), false), None);
    }

    #[test]
    fn initials_reach_a_font_nobody_wants_to_scroll_to() {
        assert!(fuzzy_matches("Times New Roman", "tnr"));
        assert!(fuzzy_matches("DejaVu Sans Mono", "dvsm"));
    }

    #[test]
    fn a_run_of_letters_still_works_the_obvious_way() {
        assert!(fuzzy_matches("Liberation Serif", "serif"));
        assert!(fuzzy_matches("Noto Sans", "noto"));
    }

    #[test]
    fn spaces_and_hyphens_never_stand_in_the_way() {
        assert!(fuzzy_matches("Noto Sans", "notosans"));
        assert!(fuzzy_matches("Noto Sans", "noto sans"));
        assert!(fuzzy_matches("IBM Plex Mono", "ibm-plex"));
    }

    #[test]
    fn the_letters_have_to_be_in_that_order() {
        assert!(!fuzzy_matches("Times New Roman", "rnt"));
        assert!(!fuzzy_matches("Arial", "arialx"));
    }

    #[test]
    fn nothing_typed_offers_everything() {
        assert!(fuzzy_matches("Arial", ""));
        assert!(fuzzy_matches("Arial", "   "));
    }

    #[test]
    fn lines_start_after_every_break() {
        assert_eq!(line_starts(""), vec![0]);
        assert_eq!(line_starts("ab\ncd\n"), vec![0, 3, 6]);
    }

    #[test]
    fn a_thumb_spans_the_part_in_view() {
        assert_eq!(thumb_span(100.0, 100.0, 0.0, 0.0), None);
        let (start, length) = thumb_span(100.0, 100.0, 100.0, 0.0).unwrap();
        assert_eq!((start, length), (0.0, 50.0));
        let (start, _) = thumb_span(100.0, 100.0, 100.0, 100.0).unwrap();
        assert_eq!(start, 50.0);
        // A huge list still gives a thumb you can grab.
        let (_, length) = thumb_span(100.0, 100.0, 1_000_000.0, 0.0).unwrap();
        assert_eq!(length, 24.0);
    }
}
