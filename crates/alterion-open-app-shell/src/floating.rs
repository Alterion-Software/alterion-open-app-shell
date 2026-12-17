//! Everything that floats over the window: the modal host, the popover host
//! and the menu built on it.
//!
//! PORT: from dioxus-ref/src/floating.rs. The old module was a layer that
//! panels were handed to so that `position: absolute` meant the window rather
//! than whatever clipped them; it existed because the native renderer had no
//! working `position: fixed`. gpui has the real thing: `deferred` paints a
//! child after everything else, and `anchored` places it against the window
//! and keeps it on screen. So there is no layer to register with any more,
//! only these three helpers, and every dialog, context menu, cell popup and
//! dropdown goes through one of them.
//!
//! Dismissal is the caller's: each helper takes an `on_dismiss` that runs on
//! a click outside (and on Escape, for the modal), and the caller clears
//! whatever state was showing it (`state.dialog = None`, a keyed open flag).

use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    MouseButton, Pixels, Point, SharedString, Window, anchored, deferred, div, prelude::*, px,
};

use crate::theme::{ActiveTheme, metrics, text};

type Dismiss = Rc<dyn Fn(&mut Window, &mut App)>;

/// Stacking order between floating things: a menu opened from inside a
/// dialog has to come out above the dialog.
pub mod layer {
    pub const MODAL: usize = 10;
    pub const POPOVER: usize = 20;
    pub const MENU: usize = 30;
}

/// A dialog over a dimmed window.
///
/// The scrim takes every click, so nothing behind is reachable while it is
/// up, which is what a modal is. `title` heads the panel; `body` is whatever
/// the dialog is (its fields, its buttons). `width` is the panel's width, the
/// height follows the content.
pub fn modal(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    width: f32,
    body: impl IntoElement,
    on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let c = *cx.colours();
    let dismiss: Dismiss = Rc::new(on_dismiss);
    let on_escape = dismiss.clone();
    let on_close = dismiss.clone();
    let panel = crate::theme::panel(cx)
        .id("modal-panel")
        .debug_selector(|| "modal-panel".into())
        .w(px(width))
        .max_h(gpui::relative(0.9))
        .flex()
        .flex_col()
        // A click inside the panel is not a click on the scrim.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .h(px(40.0))
                .flex_none()
                .border_b_1()
                .border_color(c.line_soft)
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(px(text::HEADING))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(c.ink)
                        .child(title.into()),
                )
                .child(
                    crate::controls::Button::icon_only("modal-close", "win-close")
                        .tooltip("Close")
                        .on_click(move |_, window, cx| on_close(window, cx)),
                ),
        )
        .child(div().id("modal-body").flex_1().overflow_y_scroll().p(px(16.0)).child(body));

    // The scrim is sized to the window and placed at its corner, not laid
    // out against its parent: an absolute box is laid out against the box
    // it is a child of, so a dialog mounted inside a wrapper that takes no
    // room (a host `div`, a column with nothing else in the flow, as under
    // the File page) got a scrim of no height, and the panel hung from the
    // top of the window with nothing to dim or catch clicks behind it.
    let scrim = div()
        .id(id.into())
        .flex()
            .items_center()
            .justify_center()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.45))
            .debug_selector(|| "modal-scrim".into())
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| dismiss(window, cx))
            .on_key_down(move |event, window, cx| {
                if event.keystroke.key == "escape" {
                    on_escape(window, cx);
                    cx.stop_propagation();
                }
            })
            .child(panel);
    deferred(anchored().position(Point::default()).child(FillWindow(scrim))).with_priority(layer::MODAL)
}

/// A box the size of the window, whatever it is a child of.
///
/// The size is the viewport's at layout time, so it follows a resize on the
/// next frame like everything else. Paired with `anchored` at the window's
/// corner it covers the whole window from wherever it is mounted.
struct FillWindow(gpui::Stateful<gpui::Div>);

impl Element for FillWindow {
    type RequestLayoutState = <gpui::Stateful<gpui::Div> as Element>::RequestLayoutState;
    type PrepaintState = <gpui::Stateful<gpui::Div> as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.0)
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        Element::source_location(&self.0)
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let viewport = window.viewport_size();
        let style = Styled::style(&mut self.0);
        style.size.width = Some(viewport.width.into());
        style.size.height = Some(viewport.height.into());
        self.0.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.0.prepaint(id, inspector_id, bounds, request_layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.paint(id, inspector_id, bounds, request_layout, prepaint, window, cx)
    }

    fn a11y_role(&self) -> Option<gpui::accesskit::Role> {
        self.0.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut gpui::accesskit::Node) {
        self.0.write_a11y_info(node)
    }
}

/// Anything floating at a point: a cell popup, a picker, a menu.
///
/// Placed against the window at `at` (a mouse position, or the corner of the
/// thing that opened it) and kept on screen. A click anywhere outside it runs
/// `on_dismiss`. For a dropdown's list, which belongs under its control
/// whatever the pointer did, see [`popover_below`].
pub fn popover(
    at: Point<Pixels>,
    content: impl IntoElement,
    on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let panel = crate::theme::panel(cx)
        .occlude()
        .on_mouse_down_out(move |_, window, cx| on_dismiss(window, cx))
        .child(content);
    deferred(anchored().position(at).snap_to_window_with_margin(px(8.0)).child(panel))
        .with_priority(layer::POPOVER)
}

/// A popover dropping from the bottom left corner of the control that opened
/// it, which is where a dropdown's list belongs.
///
/// Opening at the pointer put the list wherever on the control the press
/// happened to land, so the same dropdown opened in a different place each
/// time and could cover its own box. Here the panel is laid out in the flow
/// under the control and `anchored` takes that spot as its corner, so it
/// lines up with the box whatever the pointer did, and it is still kept on
/// screen. The caller's control must be `relative`, since the spot is found
/// from its bottom edge. Deferred, so it is not clipped by the ribbon or a
/// dialog that hides its overflow.
pub fn popover_below(
    content: impl IntoElement,
    on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let panel = crate::theme::panel(cx)
        .occlude()
        .on_mouse_down_out(move |_, window, cx| on_dismiss(window, cx))
        .child(content);
    div()
        .absolute()
        .left_0()
        .top(gpui::relative(1.0))
        .mt(px(2.0))
        .child(
            deferred(anchored().snap_to_window_with_margin(px(8.0)).child(panel))
                .with_priority(layer::POPOVER),
        )
        .into_any_element()
}

/// One row of a menu.
pub struct MenuItem {
    label: SharedString,
    icon: Option<SharedString>,
    checked: bool,
    separator: bool,
    on_click: Option<Dismiss>,
}

impl MenuItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            checked: false,
            separator: false,
            on_click: None,
        }
    }

    /// A rule between groups of rows.
    pub fn separator() -> Self {
        Self { separator: true, ..Self::new("") }
    }

    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

/// The width the old context menu was drawn at.
pub const MENU_WIDTH: f32 = 260.0;

/// A menu at a point: a popover of rows, as a right click opens. A row's
/// click handler is run and then the menu is dismissed, so a handler does not
/// have to close it.
pub fn menu(
    at: Point<Pixels>,
    items: Vec<MenuItem>,
    on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let (rows, close) = menu_rows(items, on_dismiss, cx);
    popover(at, rows, move |window, cx| close(window, cx), cx)
}

/// A dropdown's menu, dropping from the bottom left corner of the control
/// that opened it (see `popover_below`). The control must be `relative`.
pub fn menu_below(
    items: Vec<MenuItem>,
    on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let (rows, close) = menu_rows(items, on_dismiss, cx);
    popover_below(rows, move |window, cx| close(window, cx), cx)
}

/// The rows of a menu, and how to close it.
fn menu_rows(
    items: Vec<MenuItem>,
    on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> (gpui::Div, Dismiss) {
    let c = *cx.colours();
    let dismiss: Dismiss = Rc::new(on_dismiss);
    let rows: Vec<AnyElement> = items
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            if item.separator {
                return div().my(px(4.0)).h(px(1.0)).bg(c.line_soft).into_any_element();
            }
            let dismiss = dismiss.clone();
            let icon = item.icon.as_ref().map(|name| crate::icons::icon(name, 14.0, cx));
            let mut row = div()
                .id(("menu-row", index))
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(26.0))
                .px(px(10.0))
                .rounded(px(3.0))
                .text_size(px(text::BODY))
                .text_color(c.ink)
                .child(div().w(px(14.0)).flex_none().flex().justify_center().map(|slot| {
                    if item.checked {
                        slot.child(crate::icons::icon("check", 12.0, cx).text_color(c.accent))
                    } else {
                        slot.children(icon)
                    }
                }))
                .child(div().flex_1().whitespace_nowrap().child(item.label))
                .hover(move |s| s.bg(c.accent_dim));
            if let Some(handler) = item.on_click {
                row = row.on_click(move |_, window, cx| {
                    handler(window, cx);
                    dismiss(window, cx);
                });
            }
            row.into_any_element()
        })
        .collect();
    // At least the old context menu's width, and wider when a label needs
    // it: a fixed width cut the longer labels off at the panel's edge.
    let panel = div()
        .min_w(px(MENU_WIDTH))
        .p(px(4.0))
        .rounded(px(metrics::PANEL_RADIUS))
        .flex()
        .flex_col()
        .children(rows);
    (panel, dismiss)
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, Context, TestAppContext, Window, div, point, prelude::*, px, size};

    use crate::theme::{Palette, Theme};

    /// A window shaped like an application's while its File page is open:
    /// a column whose page is absolute over the whole window, so nothing
    /// is left in the flow, and the dialog mounted inside a plain wrapper
    /// that takes no room of its own.
    struct Backstage {
        wrapped: bool,
    }

    impl Render for Backstage {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let dialog = super::modal("probe", "Page Setup", 400.0, div().h(px(300.0)), |_, _| {}, cx);
            div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .child(div().absolute().top_0().left_0().right_0().bottom_0().occlude())
                .map(|root| {
                    if self.wrapped {
                        root.child(div().child(dialog))
                    } else {
                        root.child(dialog)
                    }
                })
        }
    }

    fn scrim_and_panel(wrapped: bool, cx: &mut TestAppContext) -> (Bounds<gpui::Pixels>, Bounds<gpui::Pixels>, Bounds<gpui::Pixels>) {
        cx.update(|cx| cx.set_global(Theme::new(Palette::Dark)));
        let (_, cx) = cx.add_window_view(|_, _| Backstage { wrapped });
        cx.simulate_resize(size(px(1200.0), px(800.0)));
        cx.run_until_parked();
        let window = Bounds { origin: point(px(0.0), px(0.0)), size: cx.update(|window, _| window.viewport_size()) };
        let scrim = cx.debug_bounds("modal-scrim").expect("the scrim is drawn");
        let panel = cx.debug_bounds("modal-panel").expect("the panel is drawn");
        (window, scrim, panel)
    }

    #[gpui::test]
    fn the_scrim_covers_the_window_when_mounted_at_the_root(cx: &mut TestAppContext) {
        let (window, scrim, panel) = scrim_and_panel(false, cx);
        assert_eq!(scrim, window);
        assert!(panel.size.height >= px(300.0), "the panel holds its body: {panel:?}");
        assert!(window.contains(&panel.origin) && window.contains(&panel.bottom_right()));
    }

    #[gpui::test]
    fn the_scrim_covers_the_window_from_inside_a_wrapper(cx: &mut TestAppContext) {
        let (window, scrim, panel) = scrim_and_panel(true, cx);
        assert_eq!(scrim, window);
        assert!(panel.size.height >= px(300.0), "the panel holds its body: {panel:?}");
        assert!(window.contains(&panel.origin) && window.contains(&panel.bottom_right()));
    }

    const SENTENCE: &str =
        "A sentence long enough that it cannot fit on one line of a box this narrow, so it has to wrap.";

    /// A box narrower than one line of a sentence, with the sentence in a
    /// flex row beside a glyph: the shape of every callout and settings row.
    /// A flex item's least width is its content's by default, and a line of
    /// text reports its unwrapped width as that, so without `min_w_0` the
    /// text keeps its one line and runs out of the box.
    struct Narrow;

    impl Render for Narrow {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                div()
                    .debug_selector(|| "narrow-box".into())
                    .w(px(240.0))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(div().size(px(16.0)).flex_none())
                            .child(div().debug_selector(|| "row-text".into()).min_w_0().child(SENTENCE)),
                    )
                    .child(crate::backstage::info_alert(SENTENCE, cx).debug_selector(|| "alert".into())),
            )
        }
    }

    #[gpui::test]
    fn long_text_in_a_flex_row_wraps_inside_its_box(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::new(Palette::Dark)));
        let (_, cx) = cx.add_window_view(|_, _| Narrow);
        cx.simulate_resize(size(px(800.0), px(600.0)));
        cx.run_until_parked();
        let narrow = cx.debug_bounds("narrow-box").expect("the box is drawn");
        let text = cx.debug_bounds("row-text").expect("the text is drawn");
        let alert = cx.debug_bounds("alert").expect("the alert is drawn");
        assert!(text.right() <= narrow.right(), "the text stays inside its box: {text:?} in {narrow:?}");
        assert!(text.size.height > px(40.0), "and wraps onto more than one line: {text:?}");
        assert!(alert.right() <= narrow.right(), "the alert stays inside the box: {alert:?} in {narrow:?}");
        // One line of the alert is 18 high inside 22 of padding; a message
        // that wrapped is taller than that.
        assert!(alert.size.height > px(60.0), "the alert's message wraps: {alert:?}");
    }
}
