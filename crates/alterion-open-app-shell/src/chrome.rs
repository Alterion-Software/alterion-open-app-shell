//! The window's own chrome: the drag region, the window buttons, the resize
//! edges, and refusing a close until the plan is safe.
//!
//! PORT: from `WindowChrome` in dioxus-ref/src/ribbon.rs and the window set
//! up in dioxus-ref/src/main.rs. The operating system's decorations are off
//! (client decorations on Linux, a transparent titlebar on macOS and Windows),
//! so everything a title bar normally does is done here.
//!
//! The ribbon's `TitleBar` owns what sits in the bar (the quick access
//! toolbar, the title); it puts [`drag_region`] where the empty bar is and
//! [`window_buttons`] at the right-hand end. [`resize_edges`] goes once, over
//! the whole window, from the workspace.

use gpui::{
    App, CursorStyle, Decorations, HitboxBehavior, MouseButton, Pixels, Point,
    ResizeEdge, Size, Window, WindowControlArea, canvas, div, prelude::*, px,
};

use crate::theme::{ActiveTheme, metrics};

/// How far in from the window's edge a press starts a resize rather than
/// landing on what is under it.
const EDGE: f32 = 5.0;

/// Whether the platform draws its own window buttons. macOS keeps its traffic
/// lights even with a transparent titlebar, so drawing ours as well would be
/// two sets.
pub fn platform_draws_buttons() -> bool {
    cfg!(target_os = "macos")
}

/// The empty stretch of the title bar: drag to move, double click to
/// maximise, right click for the window menu.
///
/// `title` is laid over the region, centred on it. The ribbon's title bar
/// passes nothing here and centres its title on the whole window instead, as
/// the old sheet's `.title-text` was.
pub fn drag_region(title: impl IntoElement) -> impl IntoElement {
    div()
        .id("drag-region")
        .flex_1()
        .h_full()
        .min_w_0()
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            if event.click_count >= 2 {
                window.zoom_window();
            } else {
                window.start_window_move();
            }
        })
        .on_mouse_down(MouseButton::Right, |event, window, _| {
            window.show_window_menu(event.position);
        })
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top_0()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .px(px(12.0))
                .overflow_hidden()
                .child(title),
        )
}

/// Minimise, maximise and close, drawn in-app. Close goes through the same
/// guard as every other way of quitting, so unsaved work is asked about.
///
/// `close` is the application's guarded quit: it asks about unsaved work and
/// closes the window only when there is none, or once it has been answered.
pub fn window_buttons(
    close: impl Fn(&mut Window, &mut App) + 'static,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let c = *cx.colours();
    let button = |id: &'static str, glyph: &'static str, size: f32, area: WindowControlArea, tip: &'static str| {
        // Close reddens on hover, with a white glyph; the others take the
        // ordinary hover tint and full ink.
        let closes = area == WindowControlArea::Close;
        let (hover, ink) = if closes { (c.danger, gpui::white()) } else { (c.hover, c.ink) };
        div()
            .id(id)
            .group(id)
            .w(px(metrics::WINDOW_BUTTON_W))
            .h(px(metrics::TITLE_BAR_H))
            .flex()
            .items_center()
            .justify_center()
            .window_control_area(area)
            .hover(move |s| s.bg(hover))
            .tooltip(crate::controls::Tooltip::text(tip))
            .child(
                crate::icons::icon(glyph, size, cx)
                    .text_color(c.ink_soft)
                    .group_hover(id, move |s| s.text_color(ink)),
            )
    };
    // Maximised, the middle button puts the window back, and says so.
    let (max_glyph, max_tip) = if window.is_maximized() {
        ("win-restore", "Restore Down")
    } else {
        ("win-max", "Maximize")
    };
    div()
        .flex()
        .flex_none()
        .when(!platform_draws_buttons(), |row| {
            row.child(
                button("win-min", "win-min", 15.0, WindowControlArea::Min, "Minimize")
                    .on_click(|_, window, _| window.minimize_window()),
            )
            .child(
                button("win-max", max_glyph, 13.0, WindowControlArea::Max, max_tip)
                    .on_click(|_, window, _| window.zoom_window()),
            )
            .child(
                button("win-close", "win-close", 14.0, WindowControlArea::Close, "Close")
                    .on_click(move |_, window, cx| close(window, cx)),
            )
        })
}

/// The invisible band around the window that resizes it. Only drawn while
/// the window has client decorations and is not tiled or maximised against
/// that edge.
pub fn resize_edges(window: &Window) -> impl IntoElement {
    let tiling = match window.window_decorations() {
        Decorations::Client { tiling } => Some(tiling),
        Decorations::Server => None,
    };
    let edge = px(EDGE);
    div().absolute().top_0().left_0().size_full().when_some(tiling, move |this, tiling| {
        if tiling.is_tiled() {
            return this;
        }
        this.child(
            canvas(
                |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                move |_, hitbox, window, _| {
                    let size = window.window_bounds().get_bounds().size;
                    if let Some(edge) = resize_edge(window.mouse_position(), edge, size) {
                        window.set_cursor_style(cursor_for(edge), &hitbox);
                    }
                },
            )
            .size_full(),
        )
    })
}

/// Start a resize if a press landed on an edge. Hung on the root, in the
/// capture phase, so it wins over whatever is drawn at the edge.
pub fn begin_resize(position: Point<Pixels>, window: &mut Window) -> bool {
    if !matches!(window.window_decorations(), Decorations::Client { tiling } if !tiling.is_tiled()) {
        return false;
    }
    let size = window.window_bounds().get_bounds().size;
    match resize_edge(position, px(EDGE), size) {
        Some(edge) => {
            window.start_window_resize(edge);
            true
        }
        None => false,
    }
}

fn cursor_for(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

fn resize_edge(pos: Point<Pixels>, edge: Pixels, size: Size<Pixels>) -> Option<ResizeEdge> {
    let top = pos.y < edge;
    let bottom = pos.y > size.height - edge;
    let left = pos.x < edge;
    let right = pos.x > size.width - edge;
    Some(match (top, bottom, left, right) {
        (true, _, true, _) => ResizeEdge::TopLeft,
        (true, _, _, true) => ResizeEdge::TopRight,
        (_, true, true, _) => ResizeEdge::BottomLeft,
        (_, true, _, true) => ResizeEdge::BottomRight,
        (true, ..) => ResizeEdge::Top,
        (_, true, ..) => ResizeEdge::Bottom,
        (_, _, true, _) => ResizeEdge::Left,
        (_, _, _, true) => ResizeEdge::Right,
        _ => return None,
    })
}

/// Refuse a close asked for from outside the application (a window manager
/// keybinding, Alt+F4, the compositor) until the plan is safe.
///
/// The old webview build had to reach under its toolkit to do this; gpui asks
/// first and lets the answer stand. The question goes through the same guard
/// as the close button: with nothing unsaved it settles at once and the
/// window closes, otherwise the unsaved changes dialog comes up and the window
/// stays where it is. When that dialog is answered, `quit_requested` is set
/// and the workspace closes the window for real.
///
/// `should_close` runs the guard and answers whether the window may go now.
pub fn guard_close(should_close: impl Fn(&mut Window, &mut App) -> bool + 'static, window: &Window, cx: &App) {
    window.on_window_should_close(cx, should_close);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn a_press_near_a_corner_resizes_diagonally() {
        let window = size(px(800.0), px(600.0));
        assert_eq!(resize_edge(point(px(1.0), px(1.0)), px(EDGE), window), Some(ResizeEdge::TopLeft));
        assert_eq!(resize_edge(point(px(799.0), px(599.0)), px(EDGE), window), Some(ResizeEdge::BottomRight));
        assert_eq!(resize_edge(point(px(400.0), px(300.0)), px(EDGE), window), None);
    }
}
