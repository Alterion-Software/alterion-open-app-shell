//! Drawings nobody clicks: a picture built as SVG markup, shown as an image.

use std::sync::Arc;

use gpui::{Image, ImageFormat};

/// A finished drawing as an image gpui can show.
///
/// gpui draws an SVG image in its own colours (unlike `svg()`, which is a one
/// colour mask), so the markup is handed to gpui's image loader as it is.
pub fn as_image(markup: String) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Svg, markup.into_bytes()))
}
