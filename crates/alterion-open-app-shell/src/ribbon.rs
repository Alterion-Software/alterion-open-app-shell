//! The ribbon's frame: the title bar, the tab strip with its File button,
//! the body that scrolls sideways, pinning and peeking, and the pieces every
//! command on it is built from.
//!
//! What the tabs hold is the application's. It implements [`RibbonView`] on
//! the view that owns the ribbon and builds its groups with a [`Kit`]; the
//! shell draws everything around them. Group and command names follow the
//! Office application each one stands in for, so the muscle memory carries
//! over.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, Focusable, IntoElement, MouseButton,
    SharedString, Stateful, WeakEntity, Window, anchored, deferred, div, prelude::*, px, relative,
};

use crate::controls::{MenuOption, TextInput, TextInputEvent, Tooltip};
use crate::floating::MenuItem;
use crate::theme::{ActiveTheme, Colours, metrics, text};

/// What a ribbon command does when pressed, given the application's host.
pub type Command<H> = Rc<dyn Fn(&H, &mut Window, &mut App)>;
/// What a caret menu does with the value of the row that was picked.
type Pick<H> = Rc<dyn Fn(&H, &str, &mut Window, &mut App)>;

/// How a ribbon dropdown sits: large, with its caption under the glyph, or
/// small beside it; and whether it can be used just now.
#[derive(Clone, Copy)]
pub struct Fit {
    pub large: bool,
    pub enabled: bool,
}

pub const LARGE: Fit = Fit { large: true, enabled: true };
pub const SMALL: Fit = Fit { large: false, enabled: true };

impl Fit {
    /// The same fit, usable only when `enabled`.
    pub fn enabled(self, enabled: bool) -> Fit {
        Fit { enabled, ..self }
    }
}

/// A menu row that only separates the rows either side of it.
pub fn is_separator(option: &MenuOption) -> bool {
    option.label.is_empty() && option.value == "-"
}

// ---------------------------------------------------------------- title bar

/// The title bar along the top of the window: the Quick Access Toolbar on
/// the left, the document's name and the product's centred on the window,
/// and the window buttons. `close` is what the close button does.
pub fn title_bar(
    title: impl Into<SharedString>,
    quick: Vec<AnyElement>,
    close: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Div {
    title_bar_with(title, quick, Vec::new(), close, window, cx)
}

/// [`title_bar`], with `trailing` (a status chip, say) between the drag
/// region and the window buttons.
pub fn title_bar_with(
    title: impl Into<SharedString>,
    quick: Vec<AnyElement>,
    trailing: Vec<AnyElement>,
    close: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Div {
    let c = *cx.colours();
    div()
        .relative()
        .h(px(metrics::TITLE_BAR_H))
        .flex_none()
        .flex()
        .items_center()
        .pl(px(6.0))
        .bg(c.surface_2)
        .text_color(c.ink)
        .border_b_1()
        .border_color(c.line_soft)
        // Room for the traffic lights, which macOS draws over this corner.
        .when(crate::chrome::platform_draws_buttons(), |bar| bar.pl(px(76.0)))
        .child(div().flex().flex_none().items_center().gap(px(1.0)).pl(px(2.0)).children(quick))
        // The title is centred on the window rather than on what is left
        // of the bar, and takes no pointer events, so a press on it still
        // reaches the drag region underneath.
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top_0()
                .h_full()
                .px(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(text::BODY))
                .text_color(c.ink_soft)
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_color(c.ink)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(title.into()),
                )
                .child(div().flex_none().child(format!("\u{a0}| {}", crate::identity::get().name))),
        )
        .child(crate::chrome::drag_region(div()))
        .children(trailing)
        .child(crate::chrome::window_buttons(close, window, cx))
}

/// One square toolbar button.
pub fn qat_button(id: impl Into<ElementId>, glyph: gpui::Svg, c: &Colours) -> Stateful<gpui::Div> {
    let (hover, pressed) = (c.hover, c.pressed);
    div()
        .id(id.into())
        .size(px(24.0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(3.0))
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .child(glyph)
}

// ---------------------------------------------------------------- combo box

/// Reads the value a box should show from the document.
type Reader = Rc<dyn Fn(&App) -> String>;
/// Applies what a box holds.
type Apply = Rc<dyn Fn(&str, &mut App)>;

/// A typeable field with a list attached, the way the Font box works.
///
/// Its own view, because both the ribbon and the context menu's mini toolbar
/// carry the font boxes, and each box holds a text input and a list that is
/// open or not. A box that follows the document (the font at the caret, the
/// title) shows what the document says whenever it is not being typed in.
pub struct ComboBox {
    id: SharedString,
    input: Entity<TextInput>,
    width: f32,
    current: Option<Reader>,
    options: Option<Rc<dyn Fn() -> Vec<String>>>,
    on_pick: Apply,
    /// Whether the list is down. It drops from the box's own bottom edge.
    open: bool,
    /// What was last applied or shown, so leaving the box without typing
    /// anything does not apply the same thing again.
    applied: String,
}

impl ComboBox {
    pub fn new(
        id: &'static str,
        placeholder: &'static str,
        width: f32,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            // Bare: the box draws the border and the fill, and a field
            // drawing its own as well was three pixels taller than the box.
            let mut input = TextInput::new(placeholder, cx).bare();
            input.set_text(initial, cx);
            input
        });
        cx.subscribe_in(&input, window, |this, _, event, window, cx| this.event(*event, window, cx))
            .detach();
        let focus = input.read(cx).focus_handle(cx);
        // Leaving the box applies what is in it, as the old field did on blur.
        cx.on_blur(&focus, window, |this, _, cx| this.apply(false, cx)).detach();
        Self {
            id: id.into(),
            input,
            width,
            current: None,
            options: None,
            on_pick: Rc::new(|_, _| {}),
            open: false,
            applied: initial.to_string(),
        }
    }

    /// Show what `current` reads whenever the box is not being typed in.
    pub fn follow(mut self, current: impl Fn(&App) -> String + 'static) -> Self {
        self.current = Some(Rc::new(current));
        self
    }

    /// The list the caret drops. A box without one has no caret.
    pub fn options(mut self, options: impl Fn() -> Vec<String> + 'static) -> Self {
        self.options = Some(Rc::new(options));
        self
    }

    pub fn on_pick(mut self, on_pick: impl Fn(&str, &mut App) + 'static) -> Self {
        self.on_pick = Rc::new(on_pick);
        self
    }

    /// Whether the list is down, so a peeked ribbon does not go up under it.
    pub fn is_open(&self) -> bool {
        self.open
    }

    fn event(&mut self, event: TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TextInputEvent::Submit => {
                self.open = false;
                self.apply(true, cx);
                cx.notify();
            }
            // Typing narrows the list while it is open.
            TextInputEvent::Changed => cx.notify(),
            TextInputEvent::Cancel => {
                let was = self.applied.clone();
                self.input.update(cx, |input, cx| input.set_text(was, cx));
                self.open = false;
                // Back to the document, so the next key is a shortcut again.
                window.blur(cx);
                cx.notify();
            }
            TextInputEvent::Leave(_)
            | TextInputEvent::SubmitBack
            | TextInputEvent::SubmitEverywhere
            | TextInputEvent::Tab { .. } => {}
        }
    }

    /// Apply what the box holds. Enter and a pick from the list always apply,
    /// since both are somebody asking for it; leaving the box applies only
    /// when something was typed.
    fn apply(&mut self, force: bool, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).text().trim().to_string();
        if !force && typed == self.applied {
            return;
        }
        self.applied = typed.clone();
        (self.on_pick)(&typed, cx);
    }

    /// Put a value picked from the list into the box and apply it.
    fn choose(&mut self, value: String, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_text(value, cx));
        self.open = false;
        self.apply(true, cx);
        cx.notify();
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = *cx.colours();
        let typed = self.input.read(cx).text().to_string();
        let options: Vec<String> = self
            .options
            .as_ref()
            .map(|options| options())
            .unwrap_or_default()
            .into_iter()
            .filter(|name| crate::controls::fuzzy_matches(name, &typed))
            .collect();
        let this = cx.entity().downgrade();
        let content = if options.is_empty() {
            div()
                .px(px(10.0))
                .py(px(7.0))
                .text_color(c.ink_faint)
                .child("No match")
                .into_any_element()
        } else {
            const ROW: f32 = 26.0;
            let height = (options.len() as f32 * ROW).min(320.0);
            let options = Rc::new(options);
            let count = options.len();
            let this = this.clone();
            crate::viewport::virtual_rows(self.id.clone(), count, move |index, _, cx| {
                let c = *cx.colours();
                let value = options[index].clone();
                let chosen = value == typed;
                let this = this.clone();
                div()
                    .id(("combo-row", index))
                    .h(px(ROW))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(9.0))
                    .rounded(px(3.0))
                    .whitespace_nowrap()
                    .text_size(px(text::BODY))
                    .text_color(if chosen { c.accent_bright } else { c.ink })
                    .hover(move |s| s.bg(c.accent_dim).text_color(c.accent_bright))
                    .child(div().w(px(12.0)).flex_none().when(chosen, |slot| {
                        slot.child(crate::icons::icon("check", 12.0, cx).text_color(c.accent))
                    }))
                    .child(value.clone())
                    .on_click(move |_, _, cx| {
                        let value = value.clone();
                        let _ = this.update(cx, |b, cx| b.choose(value, cx));
                    })
            })
            .h(px(height))
            .into_any_element()
        };
        // Drawn above the context menu as well as above the ribbon. The
        // shared popover sits under the menu layer, and the mini toolbar's
        // boxes live inside a menu.
        let panel = crate::theme::panel(cx)
            .occlude()
            .on_mouse_down_out(move |_, _, cx| {
                let _ = this.update(cx, |b, cx| {
                    b.open = false;
                    cx.notify();
                });
            })
            .child(div().min_w(px(self.width.max(120.0))).max_w(px(320.0)).p(px(4.0)).child(content));
        // Under the box's left edge, laid out there and taken as the corner
        // to anchor to, rather than wherever on the caret the pointer was
        // pressed. The same arrangement as `floating::popover_below`, at the
        // menu layer.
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

impl Render for ComboBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = *cx.colours();
        // Follow the document while nobody is typing here, so the box names
        // the font where the caret is rather than the last one picked.
        if let Some(current) = self.current.clone() {
            let typing = self.input.read(cx).focus_handle(cx).is_focused(window);
            if !typing {
                let now = current(cx);
                if now != self.applied || self.input.read(cx).text() != now {
                    self.applied = now.clone();
                    self.input.update(cx, |input, cx| input.set_text(now, cx));
                }
            }
        }

        let width = self.width;
        let was_open = self.open;
        let typing = self.input.read(cx).focus_handle(cx).is_focused(window);
        let this = cx.entity().downgrade();
        let caret = self.options.is_some().then(|| {
            div()
                .id(self.id.clone())
                .w(px(18.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .border_l_1()
                .border_color(c.line)
                .hover(move |s| s.bg(c.hover))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let _ = this.update(cx, |b, cx| {
                        b.open = !was_open;
                        cx.notify();
                    });
                    cx.stop_propagation();
                })
                .child(crate::icons::icon("caret-down", 12.0, cx).text_color(c.ink_soft))
        });
        let list = self.open.then(|| self.list(cx));

        div()
            .relative()
            .w(px(width))
            .h(px(22.0))
            .flex_none()
            .flex()
            .items_stretch()
            .border_1()
            .border_color(if typing { c.focus } else { c.line })
            .rounded(px(3.0))
            .bg(c.surface_3)
            // The field is one line tall and the box a little more, so it is
            // centred in the box rather than hung from its top.
            .child(div().flex_1().min_w_0().flex().items_center().child(self.input.clone()))
            .children(caret)
            .children(list)
    }
}

// ---------------------------------------------------------------- the frame

/// What the ribbon asks of the application: which tabs there are, which is
/// up, whether the ribbon is pinned, and what the File button opens.
pub trait RibbonHost: Clone + 'static {
    /// One of the application's tabs.
    type Tab: Copy + PartialEq + 'static;
    /// The tabs, in the order the strip shows them, after File.
    fn tabs(&self) -> &'static [Self::Tab];
    /// What a tab is called on the strip.
    fn label(&self, tab: Self::Tab) -> &'static str;
    /// The tab that is up.
    fn current(&self, cx: &App) -> Self::Tab;
    fn select(&self, tab: Self::Tab, cx: &mut App);
    /// Whether the ribbon is collapsed to its tab strip.
    fn collapsed(&self, cx: &App) -> bool;
    fn set_collapsed(&self, collapsed: bool, cx: &mut App);
    /// The File button: the backstage, at whichever page it opens on.
    fn open_file_menu(&self, cx: &mut App);
    /// A contextual tab, drawn after the others in the contextual colour
    /// under a banner, the way Office offers a tool's tab only while its
    /// object is in view. An application without one keeps the default and
    /// gets no banner row at all.
    fn contextual(&self) -> Option<Self::Tab> {
        None
    }
    /// The banner's words while the contextual tab is offered, `None` while
    /// it is not. The banner keeps its row either way, so the ribbon does not
    /// jump up and down as the object comes and goes.
    fn contextual_banner(&self, _cx: &App) -> Option<SharedString> {
        None
    }
}

/// The ribbon's own state, kept in the application's view.
#[derive(Default)]
pub struct RibbonFrame {
    /// The caret menu that is open, by its button's id. One at a time, as in
    /// Office: opening one closes the last.
    pub open: Option<SharedString>,
    /// The collapsed ribbon shown for a moment because a tab was clicked,
    /// the way Office lets a collapsed ribbon be used without pinning it.
    pub peek: bool,
}

/// The application's ribbon view.
pub trait RibbonView: Sized + 'static {
    type Host: RibbonHost;
    fn host(&self) -> &Self::Host;
    fn frame(&mut self) -> &mut RibbonFrame;
    fn frame_ref(&self) -> &RibbonFrame;
    /// The groups of a tab, built with `kit`.
    fn groups(&mut self, tab: <Self::Host as RibbonHost>::Tab, kit: &Kit<Self>, cx: &mut Context<Self>) -> Vec<AnyElement>;
    /// Whether anything of the application's own is open over the ribbon (a
    /// colour picker, a combo box's list), so a click on it does not put a
    /// peeked ribbon away. The shell's caret menus are counted already.
    fn something_open(&self, _cx: &App) -> bool {
        false
    }
}

// ------------------------------------------------------------- the ribbon

/// The tab strip: File, then the application's tabs.
fn tab_strip<V: RibbonView>(view: &V, cx: &mut Context<V>) -> AnyElement {
    let c = *cx.colours();
    let host = view.host().clone();
    let (tab, collapsed) = (host.current(cx), host.collapsed(cx));

    let tab_box = |file: bool| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .px(px(if file { 17.0 } else { 14.0 }))
            .text_size(px(text::BODY))
            .whitespace_nowrap()
            .when(file, |t| t.font_weight(gpui::FontWeight::SEMIBOLD))
    };

    let file = {
        let host = host.clone();
        tab_box(true)
            .id("tab-file")
            .bg(c.accent)
            .text_color(c.on_accent)
            .border_t_2()
            .border_color(c.accent)
            .hover(move |s| s.bg(c.accent_bright))
            .on_click(move |_, _, cx| host.open_file_menu(cx))
            .child("File")
    };

    // The contextual tab's banner, when the application has one. It repeats
    // the tabs as invisible ghosts so its label lands over the contextual
    // tab wherever that actually is, rather than at a guessed width.
    let contextual = host.contextual();
    let banner_text = contextual.and_then(|_| host.contextual_banner(cx));
    let banner = contextual.map(|_| {
        div()
            .h(px(16.0))
            .flex_none()
            .flex()
            .items_stretch()
            .overflow_hidden()
            .bg(c.surface_2)
            .child(tab_box(true).opacity(0.0).child("File"))
            .children(host.tabs().iter().map(|entry| tab_box(false).opacity(0.0).child(host.label(*entry))))
            .when_some(banner_text.clone(), |banner, text| {
                banner.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .px(px(14.0))
                        .bg(c.contextual)
                        .text_color(c.on_accent)
                        .text_size(px(9.0))
                        .font_weight(gpui::FontWeight::BOLD)
                        .rounded_t(px(4.0))
                        .whitespace_nowrap()
                        .child(text.to_uppercase()),
                )
            })
    });

    let this = cx.entity().downgrade();
    let tab_button = |entry: <V::Host as RibbonHost>::Tab, is_contextual: bool| {
        let active = tab == entry;
        let host = host.clone();
        let this = this.clone();
        let label = host.label(entry);
        let edge = if is_contextual { c.contextual } else { c.accent };
        let ink = if is_contextual {
            c.contextual
        } else if active {
            c.accent_bright
        } else {
            c.ink_soft
        };
        tab_box(false)
            .id(SharedString::from(format!("tab-{label}")))
            .border_t_2()
            .border_color(if active { edge } else { gpui::transparent_black() })
            .text_color(ink)
            .when(active, |t| t.bg(c.surface))
            .when(!active, move |t| {
                t.hover(move |s| {
                    let s = s.bg(c.hover);
                    if is_contextual { s } else { s.text_color(c.ink) }
                })
            })
            .on_click(move |event, _, cx| {
                // A double click pins or unpins the ribbon, as in Office.
                if event.click_count() >= 2 {
                    let collapsed = host.collapsed(cx);
                    host.set_collapsed(!collapsed, cx);
                    let _ = this.update(cx, |r, cx| {
                        r.frame().peek = false;
                        cx.notify();
                    });
                    return;
                }
                host.select(entry, cx);
                // A collapsed ribbon comes down over the document for one
                // command, rather than staying put.
                if collapsed {
                    let _ = this.update(cx, |r, cx| {
                        r.frame().peek = true;
                        cx.notify();
                    });
                }
            })
            .child(label)
    };

    let strip = div()
        .h(px(27.0))
        .flex_none()
        .flex()
        .items_stretch()
        .bg(c.surface_2)
        .child(file)
        .children(host.tabs().iter().map(|entry| tab_button(*entry, false)))
        .when_some(contextual.filter(|_| banner_text.is_some()), |strip, entry| strip.child(tab_button(entry, true)))
        .child(div().flex_1());
    match banner {
        Some(banner) => div().flex_none().flex().flex_col().child(banner).child(strip).into_any_element(),
        None => strip.into_any_element(),
    }
}

/// The groups of the tab that is up, in a row that scrolls sideways when
/// the window is too narrow for all of them.
fn body<V: RibbonView>(view: &mut V, floating: bool, cx: &mut Context<V>) -> AnyElement {
    let c = *cx.colours();
    let kit = Kit::new(view, cx);
    let tab = view.host().current(cx);
    let groups = view.groups(tab, &kit, cx);

    // The end of the ribbon pins or unpins it, as Office's caret does.
    let pin = {
        let host = view.host().clone();
        let this = cx.entity().downgrade();
        let (glyph, tip) = if floating {
            ("check", "Pin the Ribbon")
        } else {
            ("hide", "Collapse the Ribbon (double click a tab to bring it back)")
        };
        div()
            .id("ribbon-pin")
            .absolute()
            .right(px(4.0))
            .bottom(px(3.0))
            .size(px(18.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.0))
            .hover(move |s| s.bg(c.hover))
            .tooltip(Tooltip::text(tip))
            .on_click(move |_, _, cx| {
                host.set_collapsed(!floating, cx);
                let _ = this.update(cx, |r, cx| {
                    r.frame().peek = false;
                    cx.notify();
                });
            })
            .child(crate::icons::icon(glyph, 12.0, cx).text_color(c.ink_faint))
    };

    div()
        .relative()
        .h(px(107.0))
        .flex_none()
        .flex()
        .items_stretch()
        .bg(c.surface)
        .border_b_1()
        .border_color(c.line)
        .overflow_hidden()
        .text_color(c.ink)
        .child(
            div()
                .id("ribbon-scroll")
                .flex_1()
                .min_w_0()
                .flex()
                .items_stretch()
                .overflow_x_scroll()
                .pr(px(26.0))
                .children(groups),
        )
        .child(pin)
        .into_any_element()
}

/// The whole ribbon, the strip and the body beneath it, for the
/// application's view to return from its `render`.
pub fn render<V: RibbonView>(view: &mut V, cx: &mut Context<V>) -> gpui::Div {
    let c = *cx.colours();
    let collapsed = view.host().collapsed(cx);
    if !collapsed {
        view.frame().peek = false;
    }
    let strip = tab_strip(view, cx);

    let ribbon_body = if !collapsed {
        body(view, false, cx)
    } else {
        // Collapsed: only the line the ribbon's bottom edge drew.
        div().flex_none().border_b_1().border_color(c.line).into_any_element()
    };

    // The collapsed ribbon, brought down over the document for one command.
    // Painted after everything else so the document does not cover it, and
    // put away by a click anywhere outside it, unless that click is on one
    // of its own menus, which float outside it.
    let peek = (collapsed && view.frame_ref().peek).then(|| {
        let something_open = view.frame_ref().open.is_some() || view.something_open(cx);
        let this = cx.entity().downgrade();
        deferred(
            div()
                .absolute()
                .top(relative(1.0))
                .left_0()
                .right_0()
                .occlude()
                .shadow(cx.theme().shadow())
                .on_mouse_down_out(move |_, _, cx| {
                    if something_open {
                        return;
                    }
                    let _ = this.update(cx, |r, cx| {
                        r.frame().peek = false;
                        cx.notify();
                    });
                })
                .child(body(view, true, cx)),
        )
        .with_priority(1)
    });

    div().relative().flex_none().flex().flex_col().child(strip).child(ribbon_body).children(peek)
}

/// Everything a ribbon button needs to be built: the application's host,
/// the ribbon (for its open menu), and the palette.
pub struct Kit<V: RibbonView> {
    pub host: V::Host,
    ribbon: WeakEntity<V>,
    open: Option<SharedString>,
    /// Whether this is the collapsed ribbon shown for one command, which
    /// goes back up once a command has run.
    peek: bool,
    pub c: Colours,
}

impl<V: RibbonView> Kit<V> {
    pub fn new(view: &V, cx: &mut Context<V>) -> Self {
        Self {
            host: view.host().clone(),
            ribbon: cx.entity().downgrade(),
            open: view.frame_ref().open.clone(),
            peek: view.frame_ref().peek,
            c: *cx.colours(),
        }
    }

    /// Wrap a command so that running it from a peeked ribbon puts the
    /// ribbon away again.
    pub fn finish(&self, on: impl Fn(&V::Host, &mut Window, &mut App) + 'static) -> Command<V::Host> {
        let ribbon = self.ribbon.clone();
        let peek = self.peek;
        Rc::new(move |host, window, cx| {
            on(host, window, cx);
            if peek {
                let _ = ribbon.update(cx, |r, cx| {
                    r.frame().peek = false;
                    cx.notify();
                });
            }
        })
    }

    /// A named group: its commands above, its title below.
    pub fn group(&self, title: &'static str, children: Vec<AnyElement>) -> AnyElement {
        self.group_with(title, false, children)
    }

    /// A named group, with the dialog launcher arrow beside its title when
    /// `launcher`, where Office draws one.
    pub fn group_with(&self, title: &'static str, launcher: bool, children: Vec<AnyElement>) -> AnyElement {
        let c = self.c;
        div()
            .flex_none()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(c.line_soft)
            .pt(px(3.0))
            .px(px(6.0))
            .child(
                // Stretch, so a button with a long caption sets the height
                // and the rest come up to meet it rather than one spilling
                // past a fixed box.
                div().flex_1().flex().items_stretch().gap(px(2.0)).pb(px(2.0)).children(children),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .items_center()
                    .gap(px(4.0))
                    .pt(px(1.0))
                    .pb(px(3.0))
                    .whitespace_nowrap()
                    .text_size(px(9.5))
                    .text_color(c.ink_faint)
                    .child(title)
                    .when(launcher, |t| t.child(div().opacity(0.6).child("\u{2198}"))),
            )
            .into_any_element()
    }

    /// A large button: the glyph above, the caption below it, wrapping.
    pub fn big(
        &self,
        id: &'static str,
        glyph: &str,
        caption: &str,
        enabled: bool,
        on: impl Fn(&V::Host, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let on = self.finish(on);
        let host = self.host.clone();
        #[cfg(target_family = "wasm")]
        probe::record(id, caption, enabled, &host, &on);
        let caption = SharedString::from(caption.to_string());
        large_shell(id, &self.c)
            .tooltip(Tooltip::text(caption.clone()))
            .child(div().h(px(32.0)).flex_none().flex().items_center().child(glyph_icon(glyph, 28.0, &self.c, cx)))
            .child(div().text_center().child(caption))
            .map(|b| live(b, enabled, &self.c, move |_, window, cx| on(&host, window, cx)))
            .into_any_element()
    }

    /// A small button: glyph and caption on one line.
    pub fn small(
        &self,
        id: &'static str,
        glyph: &str,
        caption: &str,
        enabled: bool,
        on: impl Fn(&V::Host, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let on = self.finish(on);
        let host = self.host.clone();
        #[cfg(target_family = "wasm")]
        probe::record(id, caption, enabled, &host, &on);
        let caption = SharedString::from(caption.to_string());
        small_shell(id, &self.c)
            .tooltip(Tooltip::text(caption.clone()))
            .child(glyph_slot(glyph, 16.0, &self.c, cx))
            .child(div().min_w_0().overflow_hidden().text_ellipsis().child(caption))
            .map(|b| live(b, enabled, &self.c, move |_, window, cx| on(&host, window, cx)))
            .into_any_element()
    }

    /// An icon-only command, as the Font group's buttons are.
    pub fn icon_button(
        &self,
        id: &'static str,
        glyph: &'static str,
        tip: &'static str,
        on: impl Fn(&V::Host, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        self.toggle(id, glyph, tip, false, on, cx)
    }

    /// An icon-only command that is either on or off, and says which: a
    /// pressed button is filled, outlined, and underlined in the accent, so a
    /// bold button and a button the pointer happens to be over never look
    /// alike.
    pub fn toggle(
        &self,
        id: &'static str,
        glyph: &'static str,
        tip: &'static str,
        on_state: bool,
        on: impl Fn(&V::Host, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let c = self.c;
        let on = self.finish(on);
        let host = self.host.clone();
        #[cfg(target_family = "wasm")]
        probe::record(id, tip, true, &host, &on);
        let glyph = crate::icons::icon(glyph, 15.0, cx);
        let button = div()
            .id(id)
            .w(px(22.0))
            .h(px(21.0))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .border_1()
            .rounded(px(3.0))
            .tooltip(Tooltip::text(tip));
        if on_state {
            button
                .bg(c.accent_dim)
                .border_color(c.accent)
                .border_b_2()
                .hover(move |s| s.bg(c.accent_line))
                .on_click(move |_, window, cx| on(&host, window, cx))
                .child(glyph.text_color(c.accent_bright))
                .into_any_element()
        } else {
            live(button.border_color(gpui::transparent_black()), true, &c, move |_, window, cx| on(&host, window, cx))
                .child(glyph.text_color(c.ink_soft))
                .into_any_element()
        }
    }

    /// A tick box with its label, as `.rcheck` drew it.
    pub fn check(
        &self,
        id: &'static str,
        label: &'static str,
        on_state: bool,
        on: impl Fn(&V::Host, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let c = self.c;
        let on = self.finish(on);
        let host = self.host.clone();
        #[cfg(target_family = "wasm")]
        probe::record(id, label, true, &host, &on);
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(7.0))
            .h(px(20.0))
            .px(px(5.0))
            .rounded(px(3.0))
            .whitespace_nowrap()
            .text_size(px(text::SMALL))
            .hover(move |s| s.bg(c.hover))
            .on_click(move |_, window, cx| on(&host, window, cx))
            .child(
                div()
                    .size(px(12.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(2.0))
                    .border_1()
                    .border_color(if on_state { c.accent } else { c.ink_faint })
                    .when(on_state, |b| {
                        b.bg(c.accent)
                            .child(crate::icons::icon("check", 9.0, cx).text_color(c.on_accent))
                    }),
            )
            .child(label)
            .into_any_element()
    }

    /// A ribbon button that opens a menu instead of firing a single command.
    pub fn menu(
        &self,
        (id, glyph): (&'static str, &str),
        caption: impl Into<SharedString>,
        fit: Fit,
        options: Vec<MenuOption>,
        on_pick: impl Fn(&V::Host, &str, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let Fit { large, enabled } = fit;
        let c = self.c;
        let caption = caption.into();
        #[cfg(target_family = "wasm")]
        let probe_caption = caption.clone();
        let key = SharedString::from(id);
        let was_open = self.open.as_ref() == Some(&key);
        let ribbon = self.ribbon.clone();
        let caret = crate::icons::icon("caret-down", 12.0, cx).text_color(c.ink_soft).opacity(0.65);

        let shell = if large {
            large_shell(id, &c)
                .child(div().h(px(32.0)).flex_none().flex().items_center().child(glyph_icon(glyph, 28.0, &c, cx)))
                .child(div().text_center().child(caption.clone()))
                .child(caret)
        } else {
            small_shell(id, &c)
                .child(glyph_slot(glyph, 16.0, &c, cx))
                // An icon-only menu (case, highlight, spacing) has no caption,
                // and an empty box beside its glyph would only push the caret
                // away from it.
                .when(!caption.is_empty(), |b| {
                    b.child(div().min_w_0().overflow_hidden().text_ellipsis().child(caption.clone()))
                })
                .child(caret)
        };
        let shell = shell
            .when(!caption.is_empty(), |b| b.tooltip(Tooltip::text(caption)))
            .when(was_open, |b| b.bg(c.accent_dim).border_color(c.accent_line));

        // A press rather than a click, so a second press on the button closes
        // the menu it opened instead of the menu's own outside click closing
        // it and this one opening it again. Which of the two runs first does
        // not matter: both end with the menu closed.
        let shell = if enabled {
            shell
                .hover(move |s| s.bg(c.hover).border_color(c.line))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let key = key.clone();
                    let _ = ribbon.update(cx, |r, cx| {
                        r.frame().open = if was_open { None } else { Some(key) };
                        cx.notify();
                    });
                    cx.stop_propagation();
                })
        } else {
            shell.opacity(0.32)
        };

        let pick: Pick<V::Host> = Rc::new(on_pick);
        #[cfg(target_family = "wasm")]
        for option in options.iter().filter(|option| !is_separator(option)) {
            let (pick, value) = (pick.clone(), option.value.clone());
            let on: Command<V::Host> = Rc::new(move |host, window, cx| pick(host, &value, window, cx));
            probe::record(
                format!("{id}:{}", option.value),
                &format!("{} > {}", probe_caption, option.label),
                enabled,
                &self.host,
                &self.finish(move |host, window, cx| on(host, window, cx)),
            );
        }
        let menu = was_open.then(|| {
            let finish = self.finish(|_, _, _| {});
            let items = options
                .iter()
                .map(|option| {
                    if is_separator(option) {
                        return MenuItem::separator();
                    }
                    let (pick, finish, host) = (pick.clone(), finish.clone(), self.host.clone());
                    let value = option.value.clone();
                    MenuItem::new(option.label.clone())
                        .icon(option.glyph.clone())
                        .checked(option.checked)
                        .on_click(move |window, cx| {
                            pick(&host, &value, window, cx);
                            finish(&host, window, cx);
                        })
                })
                .collect();
            let ribbon = self.ribbon.clone();
            crate::floating::menu_below(
                items,
                move |_, cx| {
                    let _ = ribbon.update(cx, |r, cx| {
                        r.frame().open = None;
                        cx.notify();
                    });
                },
                cx,
            )
        });

        div().relative().flex().flex_none().child(shell).children(menu).into_any_element()
    }
}

/// The box a large button is drawn in, as `.rbtn-lg`.
pub fn large_shell(id: &'static str, c: &Colours) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .flex_col()
        .items_center()
        .gap(px(2.0))
        .min_w(px(48.0))
        .max_w(px(76.0))
        // A minimum rather than a fixed height. A long caption wraps to three
        // lines, and against a fixed height it simply spilled out of the
        // button.
        .min_h(px(66.0))
        .pt(px(4.0))
        .px(px(5.0))
        .pb(px(2.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .rounded(px(3.0))
        .text_size(px(text::SMALL))
        .line_height(relative(1.15))
        .text_color(c.ink)
}

/// The box a small button is drawn in, as `.rbtn-sm`.
pub fn small_shell(id: &'static str, c: &Colours) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.0))
        .h(px(21.0))
        .px(px(6.0))
        .max_w(px(178.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .rounded(px(3.0))
        .whitespace_nowrap()
        .text_size(px(text::SMALL))
        .text_color(c.ink)
}

/// Hover, press and click for an enabled button, or the faded look of a
/// disabled one, which takes no clicks at all.
pub fn live(
    button: Stateful<gpui::Div>,
    enabled: bool,
    c: &Colours,
    on: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<gpui::Div> {
    if !enabled {
        return button.opacity(0.32);
    }
    let (hover, line, pressed) = (c.hover, c.line, c.pressed);
    button
        .hover(move |s| s.bg(hover).border_color(line))
        .active(move |s| s.bg(pressed))
        .on_click(on)
}

/// A ribbon glyph. An icon that carries no tint of its own takes the accent,
/// as everything in the old ribbon's `.glyph` box did.
pub fn glyph_icon(name: &str, size: f32, c: &Colours, cx: &App) -> gpui::Svg {
    let icon = crate::icons::icon(name, size, cx);
    if crate::icons::has_tint(name) { icon } else { icon.text_color(c.accent) }
}

/// A small glyph in its fixed 16 pixel slot, so captions beside it line up.
pub fn glyph_slot(name: &str, size: f32, c: &Colours, cx: &App) -> gpui::Div {
    div()
        .w(px(16.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(glyph_icon(name, size, c, cx))
}

pub fn col(children: Vec<AnyElement>) -> AnyElement {
    div().flex().flex_col().gap(px(1.0)).children(children).into_any_element()
}

pub fn row(children: Vec<AnyElement>) -> AnyElement {
    div().flex().items_center().gap(px(2.0)).children(children).into_any_element()
}


/// The ribbon's commands as last drawn, for the browser build's tests: they
/// list what the visible tab offers and run one by id, as a click would,
/// without knowing where on the canvas it was drawn.
#[cfg(target_family = "wasm")]
pub mod probe {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{App, Window};

    type Run = Rc<dyn Fn(&mut Window, &mut App)>;

    thread_local! {
        static SEEN: RefCell<Vec<(String, String, bool, Run)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn record<H: Clone + 'static>(
        id: impl Into<String>,
        caption: &str,
        enabled: bool,
        host: &H,
        on: &super::Command<H>,
    ) {
        let id = id.into();
        let (host, on) = (host.clone(), on.clone());
        let run: Run = Rc::new(move |window, cx| on(&host, window, cx));
        SEEN.with(|seen| {
            let mut seen = seen.borrow_mut();
            seen.retain(|(seen_id, ..)| *seen_id != id);
            seen.push((id, caption.to_string(), enabled, run));
        });
    }

    /// Forget what was drawn, before switching tabs.
    pub fn clear() {
        SEEN.with(|seen| seen.borrow_mut().clear());
    }

    /// Every command drawn since the last clear: id, caption, enabled.
    pub fn commands() -> Vec<(String, String, bool)> {
        SEEN.with(|seen| seen.borrow().iter().map(|(id, caption, enabled, _)| (id.clone(), caption.clone(), *enabled)).collect())
    }

    /// The command with this id, to run as a click would.
    pub fn find(id: &str) -> Option<Run> {
        SEEN.with(|seen| seen.borrow().iter().find(|(seen_id, ..)| *seen_id == id).map(|(.., run)| run.clone()))
    }
}
