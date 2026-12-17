//! The default control bar: play and pause, a scrubber, the time, a mute
//! button and a volume slider, in the Alterion palette.

use std::time::Duration;

use gpui::{
    App, Bounds, CursorStyle, DispatchPhase, Element, ElementId, Entity, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, InteractiveElement, IntoElement, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, PathBuilder, Pixels,
    Point, RenderOnce, SharedString, StatefulInteractiveElement, Style, Styled, Window, canvas, div,
    fill, point, px, rgb, rgba, size,
};

use super::player::{Slider, VideoPlayer};

/// The control bar's colours and size. The default is the Alterion dark
/// palette (near-black surface, muted teal accent, pale teal text);
/// [`ControlBarStyle::light`] is the light one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControlBarStyle {
    /// The bar's fill.
    pub background: Hsla,
    /// Icons and the time.
    pub foreground: Hsla,
    /// The played part of the scrubber, the volume level and hovers.
    pub accent: Hsla,
    /// The unplayed part of the sliders.
    pub track: Hsla,
    /// The bar's height.
    pub height: Pixels,
    /// The bar's corner radius.
    pub radius: Pixels,
}

impl Default for ControlBarStyle {
    fn default() -> Self {
        Self {
            background: rgba(0x131718eb).into(),
            foreground: rgb(0xd8e7e8).into(),
            accent: rgb(0x81b5b5).into(),
            track: rgb(0x27302f).into(),
            height: px(36.0),
            radius: px(6.0),
        }
    }
}

impl ControlBarStyle {
    /// The Alterion light palette.
    pub fn light() -> Self {
        Self {
            background: rgba(0xffffffeb).into(),
            foreground: rgb(0x10201f).into(),
            accent: rgb(0x2f5f5e).into(),
            track: rgb(0xd2dedd).into(),
            ..Self::default()
        }
    }
}

/// `m:ss`, or `h:mm:ss` past an hour.
fn format_time(time: Duration) -> String {
    let seconds = time.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

/// The default control bar for `player`.
#[derive(IntoElement)]
pub struct VideoControls {
    player: Entity<VideoPlayer>,
    style: ControlBarStyle,
}

/// The default control bar for `player`, in the Alterion dark palette.
pub fn video_controls(player: &Entity<VideoPlayer>) -> VideoControls {
    VideoControls { player: player.clone(), style: ControlBarStyle::default() }
}

impl VideoControls {
    /// Uses other colours or another size.
    pub fn bar_style(mut self, style: ControlBarStyle) -> Self {
        self.style = style;
        self
    }
}

fn icon_button(id: ElementId, style: ControlBarStyle) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(26.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(move |hovered| hovered.bg(style.accent.opacity(0.14)))
}

fn paint_play(bounds: Bounds<Pixels>, colour: Hsla, window: &mut Window) {
    let mut path = PathBuilder::fill();
    path.move_to(bounds.origin);
    path.line_to(point(bounds.right(), bounds.center().y));
    path.line_to(bounds.bottom_left());
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}

fn paint_pause(bounds: Bounds<Pixels>, colour: Hsla, window: &mut Window) {
    let bar = size(bounds.size.width * 0.34, bounds.size.height);
    window.paint_quad(fill(Bounds { origin: bounds.origin, size: bar }, colour));
    let right = point(bounds.right() - bar.width, bounds.top());
    window.paint_quad(fill(Bounds { origin: right, size: bar }, colour));
}

fn paint_speaker(bounds: Bounds<Pixels>, colour: Hsla, muted: bool, window: &mut Window) {
    let unit = bounds.size.height / 12.0;
    let body = Bounds {
        origin: point(bounds.left(), bounds.top() + unit * 4.0),
        size: size(unit * 3.0, unit * 4.0),
    };
    window.paint_quad(fill(body, colour));
    let mut cone = PathBuilder::fill();
    cone.move_to(point(bounds.left() + unit * 2.0, bounds.top() + unit * 4.0));
    cone.line_to(point(bounds.left() + unit * 6.0, bounds.top()));
    cone.line_to(point(bounds.left() + unit * 6.0, bounds.bottom()));
    cone.line_to(point(bounds.left() + unit * 2.0, bounds.top() + unit * 8.0));
    cone.close();
    if let Ok(path) = cone.build() {
        window.paint_path(path, colour);
    }
    if muted {
        let mut cross = PathBuilder::stroke(unit * 1.2);
        cross.move_to(point(bounds.left() + unit * 8.0, bounds.top() + unit * 4.0));
        cross.line_to(point(bounds.right(), bounds.top() + unit * 8.0));
        cross.move_to(point(bounds.right(), bounds.top() + unit * 4.0));
        cross.line_to(point(bounds.left() + unit * 8.0, bounds.top() + unit * 8.0));
        if let Ok(path) = cross.build() {
            window.paint_path(path, colour);
        }
    } else {
        // Two bars of rising height stand in for sound waves.
        for (step, height) in [(8.0, 4.0), (10.5, 8.0)] {
            let wave = Bounds {
                origin: point(bounds.left() + unit * step, bounds.center().y - unit * height / 2.0),
                size: size(unit * 1.2, unit * height),
            };
            window.paint_quad(fill(wave, colour));
        }
    }
}

impl RenderOnce for VideoControls {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = self.style;
        let player = self.player.read(cx);
        let playing = player.is_playing();
        let muted = player.is_muted() || player.volume() <= 0.0;
        let volume = if player.is_muted() { 0.0 } else { player.volume() };
        let position = player.position();
        let start = player.trim_start();
        let end = player.end();
        let fraction = end.map_or(0.0, |end| {
            let span = end.saturating_sub(start).as_secs_f64();
            if span > 0.0 { (position.saturating_sub(start).as_secs_f64() / span) as f32 } else { 0.0 }
        });
        let time: SharedString = match end {
            Some(end) => format!("{} / {}", format_time(position.saturating_sub(start)), format_time(end.saturating_sub(start))),
            None => format_time(position.saturating_sub(start)),
        }
        .into();
        let key = self.player.entity_id().as_u64();
        let foreground = style.foreground;

        let toggle = self.player.clone();
        let play_button = icon_button(ElementId::NamedInteger("alterion-video-play".into(), key), style)
            .on_click(move |_, _, cx| toggle.update(cx, |player, cx| player.toggle(cx)))
            .child(
                canvas(|_, _, _| (), move |bounds, (), window, _| {
                    if playing { paint_pause(bounds, foreground, window) } else { paint_play(bounds, foreground, window) }
                })
                .size(px(12.0)),
            );

        let mute = self.player.clone();
        let mute_button = icon_button(ElementId::NamedInteger("alterion-video-mute".into(), key), style)
            .on_click(move |_, _, cx| {
                mute.update(cx, |player, cx| {
                    let muted = player.is_muted();
                    player.set_muted(!muted, cx);
                })
            })
            .child(
                canvas(|_, _, _| (), move |bounds, (), window, _| paint_speaker(bounds, foreground, muted, window))
                    .w(px(14.0))
                    .h(px(12.0)),
            );

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(8.0))
            .h(style.height)
            .w_full()
            .bg(style.background)
            .rounded(style.radius)
            .text_color(style.foreground)
            .text_size(px(12.0))
            .child(play_button)
            .child(div().flex_none().child(time))
            .child(SliderBar { player: self.player.clone(), slider: Slider::Position, value: fraction, style })
            .child(mute_button)
            .child(SliderBar { player: self.player, slider: Slider::Volume, value: volume, style })
    }
}

/// A horizontal slider driving one of the player's sliders.
struct SliderBar {
    player: Entity<VideoPlayer>,
    slider: Slider,
    value: f32,
    style: ControlBarStyle,
}

impl Element for SliderBar {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.height = px(18.0).into();
        match self.slider {
            // The scrubber takes the room the rest of the bar leaves.
            Slider::Position => {
                style.flex_grow = 1.0;
                style.min_size.width = px(48.0).into();
            }
            Slider::Volume => style.size.width = px(72.0).into(),
        }
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _layout: &mut (),
        window: &mut Window,
        _cx: &mut App,
    ) -> Hitbox {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _layout: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let style = self.style;
        let value = self.value.clamp(0.0, 1.0);
        let thumb = px(10.0);
        // The track is inset by half the thumb so the thumb stays inside.
        let left = bounds.left() + thumb / 2.0;
        let width = (bounds.size.width - thumb).max(px(1.0));
        let track = Bounds {
            origin: point(left, bounds.center().y - px(2.0)),
            size: size(width, px(4.0)),
        };
        window.paint_quad(fill(track, style.track).corner_radii(px(2.0)));
        let played = Bounds { size: size(width * value, px(4.0)), ..track };
        window.paint_quad(fill(played, style.accent).corner_radii(px(2.0)));
        let knob = Bounds {
            origin: point(left + width * value - thumb / 2.0, bounds.center().y - thumb / 2.0),
            size: size(thumb, thumb),
        };
        window.paint_quad(fill(knob, style.foreground).corner_radii(thumb / 2.0));
        window.set_cursor_style(CursorStyle::PointingHand, hitbox);

        let fraction = move |position: Point<Pixels>| f32::from(position.x - left) / f32::from(width);
        let slider = self.slider;

        let player = self.player.clone();
        let target = hitbox.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && event.button == MouseButton::Left && target.is_hovered(window) {
                player.update(cx, |player, cx| player.slide(slider, fraction(event.position), false, cx));
                cx.stop_propagation();
            }
        });
        let player = self.player.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble && player.read(cx).dragging == Some(slider) {
                player.update(cx, |player, cx| player.slide(slider, fraction(event.position), false, cx));
            }
        });
        let player = self.player.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble && player.read(cx).dragging == Some(slider) {
                player.update(cx, |player, cx| player.slide(slider, fraction(event.position), true, cx));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_like_a_player_shows_them() {
        assert_eq!(format_time(Duration::from_millis(5_900)), "0:05");
        assert_eq!(format_time(Duration::from_secs(125)), "2:05");
        assert_eq!(format_time(Duration::from_secs(3_725)), "1:02:05");
    }
}
