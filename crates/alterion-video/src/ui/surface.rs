//! The element that paints a player's current picture.

use gpui::{
    App, Bounds, Corners, Element, ElementId, Entity, GlobalElementId, Hsla, InspectorElementId,
    IntoElement, LayoutId, ParentElement, Pixels, RenderOnce, Size, Style, StyleRefinement, Styled,
    Window, div, fill, point, px, relative, size,
};

use super::player::{Picture, VideoPlayer};
use crate::geometry::{ObjectFit, fit_rect};
use crate::playback::SurfaceGeometry;

/// A player's picture, laid out like any other element.
///
/// Size and position it with the usual styling methods. In a scaled slide
/// canvas or a full-screen show it decodes at the size it is painted, so a
/// 4K clip in a small box costs what a small clip costs.
#[derive(IntoElement)]
pub struct VideoSurface {
    player: Entity<VideoPlayer>,
    fit: ObjectFit,
    radius: Pixels,
    degrees: f32,
    letterbox: Option<Hsla>,
    style: StyleRefinement,
}

/// The picture of `player`, contained in its box with no rounding.
pub fn video_surface(player: &Entity<VideoPlayer>) -> VideoSurface {
    VideoSurface {
        player: player.clone(),
        fit: ObjectFit::Contain,
        radius: px(0.0),
        degrees: 0.0,
        letterbox: None,
        style: StyleRefinement::default(),
    }
}

impl VideoSurface {
    /// How the picture fills the box.
    pub fn fit(mut self, fit: ObjectFit) -> Self {
        self.fit = fit;
        self
    }

    /// Rounds the picture's corners.
    pub fn corner_radius(mut self, radius: Pixels) -> Self {
        self.radius = radius;
        self
    }

    /// Turns the box clockwise about its centre, for a rotated slide shape.
    /// gpui cannot turn an image, so the decode thread bakes the turn into
    /// the frames; the element is laid out unturned and paints the turned
    /// picture centred on it.
    pub fn rotation(mut self, degrees: f32) -> Self {
        self.degrees = degrees;
        self
    }

    /// Paints the bars around a contained picture in this colour.
    pub fn letterbox(mut self, colour: impl Into<Hsla>) -> Self {
        self.letterbox = Some(colour.into());
        self
    }
}

impl Styled for VideoSurface {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for VideoSurface {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Fades are an opacity, and only a div applies opacity to what it
        // paints, so the canvas sits inside one.
        let opacity = self.player.read(cx).opacity();
        let mut container = div().opacity(opacity);
        *container.style() = self.style;
        container.child(SurfaceCanvas {
            player: self.player,
            fit: self.fit,
            radius: self.radius,
            degrees: self.degrees,
            letterbox: self.letterbox,
        })
    }
}

struct SurfaceCanvas {
    player: Entity<VideoPlayer>,
    fit: ObjectFit,
    radius: Pixels,
    degrees: f32,
    letterbox: Option<Hsla>,
}

struct PaintPlan {
    picture: Option<Picture>,
    retired: Vec<std::sync::Arc<gpui::RenderImage>>,
    rotated: bool,
}

impl Element for SurfaceCanvas {
    type RequestLayoutState = ();
    type PrepaintState = PaintPlan;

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
        let style = Style {
            size: Size { width: relative(1.0).into(), height: relative(1.0).into() },
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> PaintPlan {
        let scale = window.scale_factor();
        let geometry = SurfaceGeometry {
            width: f32::from(bounds.size.width) * scale,
            height: f32::from(bounds.size.height) * scale,
            fit: self.fit,
            radius: f32::from(self.radius) * scale,
            degrees: self.degrees,
        };
        let (picture, retired) = self.player.update(cx, |player, _| {
            player.set_geometry(geometry);
            (player.picture().cloned(), player.take_retired())
        });
        PaintPlan { picture, retired, rotated: geometry.is_rotated() }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _layout: &mut (),
        plan: &mut PaintPlan,
        window: &mut Window,
        _cx: &mut App,
    ) {
        for image in plan.retired.drain(..) {
            // Releasing an image the atlas never held is a no-op, and a
            // failure here only means the atlas evicts it later itself.
            window.drop_image(image).ok();
        }
        let corners = Corners::all(self.radius);
        if let (Some(colour), false) = (self.letterbox, plan.rotated) {
            window.paint_quad(fill(bounds, colour).corner_radii(corners));
        }
        let Some(picture) = plan.picture.clone() else { return };

        if picture.composed {
            // Already turned and rounded: paint it at its own size, centred
            // on the box it was made for.
            let scale = window.scale_factor();
            let extent = size(px(picture.width as f32 / scale), px(picture.height as f32 / scale));
            let centre = bounds.center();
            let origin = point(centre.x - extent.width / 2.0, centre.y - extent.height / 2.0);
            let rect = Bounds { origin, size: extent };
            window.paint_image(rect, rect, Corners::default(), picture.image, 0, false).ok();
            return;
        }

        let rect = fit_rect(
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
            picture.aspect,
            self.fit,
        );
        let image_bounds = Bounds {
            origin: point(bounds.origin.x + px(rect.x), bounds.origin.y + px(rect.y)),
            size: size(px(rect.width), px(rect.height)),
        };
        // The visible part is the box clipped to the picture, so a covered
        // picture is cropped and a contained one keeps its letterbox, and
        // the corners round whichever is smaller.
        window.paint_image(bounds, image_bounds, corners, picture.image, 0, false).ok();
    }
}
