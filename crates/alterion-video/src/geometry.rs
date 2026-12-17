//! Where the picture goes in its box, and the CPU work for the cases gpui's
//! image primitive cannot draw: quarter turns from file metadata, and
//! arbitrary rotation with rounded corners for rotated slide shapes.

/// A clockwise quarter-turn count, the only rotations container metadata
/// uses in practice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rotation {
    /// Upright already.
    #[default]
    None,
    /// A quarter turn clockwise.
    Cw90,
    /// Upside down.
    Cw180,
    /// A quarter turn anticlockwise.
    Cw270,
}

impl Rotation {
    /// The nearest quarter turn to a clockwise angle in degrees.
    pub fn from_degrees(degrees: f64) -> Self {
        let quarter = (degrees / 90.0).round() as i64;
        match quarter.rem_euclid(4) {
            1 => Rotation::Cw90,
            2 => Rotation::Cw180,
            3 => Rotation::Cw270,
            _ => Rotation::None,
        }
    }

    /// Whether the turn makes the picture's width its height.
    pub fn swaps_axes(self) -> bool {
        matches!(self, Rotation::Cw90 | Rotation::Cw270)
    }
}

/// How the picture fills the box it is laid out in, named after the CSS
/// `object-fit` values they behave like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ObjectFit {
    /// The whole picture, as large as fits, with bars on two sides.
    #[default]
    Contain,
    /// The box filled, the picture cropped on two sides.
    Cover,
    /// The box filled and the picture stretched to it.
    Fill,
}

/// A rectangle in floating point pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// Where a picture of the given aspect goes inside a box of the given size,
/// relative to the box's top left corner. With `Cover` the result is larger
/// than the box and the caller clips it.
pub fn fit_rect(box_width: f32, box_height: f32, aspect: f64, fit: ObjectFit) -> RectF {
    let aspect = if aspect.is_finite() && aspect > 0.0 { aspect as f32 } else { 1.0 };
    let full = RectF { x: 0.0, y: 0.0, width: box_width, height: box_height };
    if box_width <= 0.0 || box_height <= 0.0 || fit == ObjectFit::Fill {
        return full;
    }
    let box_aspect = box_width / box_height;
    let wider = aspect > box_aspect;
    // Contain fits the long side, cover fits the short one.
    let match_width = match fit {
        ObjectFit::Contain => wider,
        _ => !wider,
    };
    let (width, height) = if match_width {
        (box_width, box_width / aspect)
    } else {
        (box_height * aspect, box_height)
    };
    RectF { x: (box_width - width) / 2.0, y: (box_height - height) / 2.0, width, height }
}

/// The size to decode to for a picture painted at `painted`, never larger
/// than the picture itself. Scaling down in the decoder costs less than
/// converting every pixel of a 4K frame only for the GPU to throw most of
/// them away when it is shown in a 640 pixel slide box.
pub fn decode_size(painted: (f32, f32), source: (u32, u32)) -> (u32, u32) {
    let (source_width, source_height) = (source.0.max(1) as f32, source.1.max(1) as f32);
    let (mut width, mut height) = (painted.0.ceil().max(1.0), painted.1.ceil().max(1.0));
    // Shrink both axes by the same factor, so a stretched fill keeps the
    // proportion it asked for while staying within the source.
    let over = (width / source_width).max(height / source_height);
    if over > 1.0 {
        width /= over;
        height /= over;
    }
    (width.round().max(1.0) as u32, height.round().max(1.0) as u32)
}

/// Turns a BGRA picture by a quarter-turn count into `out`, returning the
/// new width and height. Every pixel is copied, never blended.
pub fn rotate_quarter(
    src: &[u8],
    width: u32,
    height: u32,
    rotation: Rotation,
    out: &mut Vec<u8>,
) -> (u32, u32) {
    let (w, h) = (width as usize, height as usize);
    out.resize(w * h * 4, 0);
    let (out_w, out_h) = if rotation.swaps_axes() { (h, w) } else { (w, h) };
    for y in 0..h {
        let row = &src[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            let (ox, oy) = match rotation {
                Rotation::None => (x, y),
                Rotation::Cw90 => (h - 1 - y, x),
                Rotation::Cw180 => (w - 1 - x, h - 1 - y),
                Rotation::Cw270 => (y, w - 1 - x),
            };
            let at = (oy * out_w + ox) * 4;
            out[at..at + 4].copy_from_slice(&row[x * 4..x * 4 + 4]);
        }
    }
    (out_w as u32, out_h as u32)
}

/// What [`compose`] draws: a box of `box_width` by `box_height` device
/// pixels with the picture placed at `image` inside it, corners rounded by
/// `radius`, turned clockwise by `degrees` about its centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Composition {
    /// The box's width before turning.
    pub box_width: f32,
    /// The box's height before turning.
    pub box_height: f32,
    /// Where the picture sits in the box, from [`fit_rect`].
    pub image: RectF,
    /// The corner radius, in the same pixels.
    pub radius: f32,
    /// The clockwise turn in degrees.
    pub degrees: f32,
}

impl Composition {
    /// The size of the turned box's bounding rectangle, which is the size of
    /// the picture [`compose`] writes.
    pub fn output_size(&self) -> (u32, u32) {
        let (sin, cos) = self.degrees.to_radians().sin_cos();
        let width = self.box_width * cos.abs() + self.box_height * sin.abs();
        let height = self.box_width * sin.abs() + self.box_height * cos.abs();
        // Trigonometry leaves a residue like 4.0000001 at a quarter turn,
        // which must not round up to a whole extra column.
        let snap = |extent: f32| (extent - 1e-3).ceil().max(1.0) as u32;
        (snap(width), snap(height))
    }
}

/// Signed distance from a point to the edge of a rounded rectangle centred
/// on the origin with half extents `half_w`, `half_h`: negative inside.
fn rounded_rect_distance(x: f32, y: f32, half_w: f32, half_h: f32, radius: f32) -> f32 {
    let radius = radius.min(half_w).min(half_h).max(0.0);
    let qx = x.abs() - (half_w - radius);
    let qy = y.abs() - (half_h - radius);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - radius
}

/// Draws `src` (BGRA, `src_width` by `src_height`) as described by `layout`
/// into `out`, returning the output size. Outside the rounded box the
/// output is transparent, and the edge is antialiased over one pixel.
///
/// gpui can only paint axis-aligned images with axis-aligned corners, so a
/// video on a rotated slide shape is turned here, on the decode thread,
/// with bilinear sampling. The cost is one sample per output pixel, which is
/// why the decoder first scales the picture down to the painted size.
pub fn compose(
    src: &[u8],
    src_width: u32,
    src_height: u32,
    layout: &Composition,
    out: &mut Vec<u8>,
) -> (u32, u32) {
    let (out_w, out_h) = layout.output_size();
    out.resize(out_w as usize * out_h as usize * 4, 0);
    let (sin, cos) = layout.degrees.to_radians().sin_cos();
    let (half_w, half_h) = (layout.box_width / 2.0, layout.box_height / 2.0);
    let (centre_x, centre_y) = (out_w as f32 / 2.0, out_h as f32 / 2.0);
    let scale_x = src_width as f32 / layout.image.width.max(f32::EPSILON);
    let scale_y = src_height as f32 / layout.image.height.max(f32::EPSILON);
    let stride = src_width as usize * 4;

    for (row_index, row) in out.chunks_exact_mut(out_w as usize * 4).enumerate() {
        let dy = row_index as f32 + 0.5 - centre_y;
        for (column, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let dx = column as f32 + 0.5 - centre_x;
            // Undo the clockwise turn to find the point in the box.
            let bx = cos * dx + sin * dy;
            let by = -sin * dx + cos * dy;
            let coverage = (0.5 - rounded_rect_distance(bx, by, half_w, half_h, layout.radius))
                .clamp(0.0, 1.0);
            if coverage <= 0.0 {
                *pixel = [0, 0, 0, 0];
                continue;
            }
            let u = (bx + half_w - layout.image.x) * scale_x - 0.5;
            let v = (by + half_h - layout.image.y) * scale_y - 0.5;
            if u < -0.5 || v < -0.5 || u > src_width as f32 - 0.5 || v > src_height as f32 - 0.5 {
                // The letterbox: inside the box but outside the picture.
                *pixel = [0, 0, 0, 0];
                continue;
            }
            let x0 = u.floor().clamp(0.0, (src_width - 1) as f32);
            let y0 = v.floor().clamp(0.0, (src_height - 1) as f32);
            let (fx, fy) = ((u - x0).clamp(0.0, 1.0), (v - y0).clamp(0.0, 1.0));
            let (x0, y0) = (x0 as usize, y0 as usize);
            let x1 = (x0 + 1).min(src_width as usize - 1);
            let y1 = (y0 + 1).min(src_height as usize - 1);
            let top = y0 * stride;
            let bottom = y1 * stride;
            for channel in 0..4 {
                let sample = |at: usize| f32::from(src[at + channel]);
                let upper = sample(top + x0 * 4) * (1.0 - fx) + sample(top + x1 * 4) * fx;
                let lower = sample(bottom + x0 * 4) * (1.0 - fx) + sample(bottom + x1 * 4) * fx;
                let mut value = upper * (1.0 - fy) + lower * fy;
                if channel == 3 {
                    value *= coverage;
                }
                pixel[channel] = value.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    (out_w, out_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn contain_letterboxes_a_wide_picture() {
        let rect = fit_rect(400.0, 400.0, 2.0, ObjectFit::Contain);
        assert!(close(rect.width, 400.0) && close(rect.height, 200.0));
        assert!(close(rect.x, 0.0) && close(rect.y, 100.0));
    }

    #[test]
    fn cover_overflows_and_centres() {
        let rect = fit_rect(400.0, 400.0, 2.0, ObjectFit::Cover);
        assert!(close(rect.width, 800.0) && close(rect.height, 400.0));
        assert!(close(rect.x, -200.0) && close(rect.y, 0.0));
    }

    #[test]
    fn fill_is_the_box() {
        let rect = fit_rect(300.0, 100.0, 0.5, ObjectFit::Fill);
        assert_eq!(rect, RectF { x: 0.0, y: 0.0, width: 300.0, height: 100.0 });
    }

    #[test]
    fn decode_size_never_upscales() {
        assert_eq!(decode_size((3840.0, 2160.0), (1920, 1080)), (1920, 1080));
        assert_eq!(decode_size((640.0, 360.0), (3840, 2160)), (640, 360));
        // A stretched fill keeps its proportion when it has to shrink.
        assert_eq!(decode_size((4000.0, 1000.0), (2000, 2000)), (2000, 500));
    }

    #[test]
    fn rotation_from_display_matrix_angles() {
        assert_eq!(Rotation::from_degrees(90.0), Rotation::Cw90);
        assert_eq!(Rotation::from_degrees(-90.0), Rotation::Cw270);
        assert_eq!(Rotation::from_degrees(180.0), Rotation::Cw180);
        assert_eq!(Rotation::from_degrees(359.0), Rotation::None);
    }

    /// A 3 by 2 picture whose pixel at (x, y) has blue = x and green = y.
    fn coordinates_picture() -> Vec<u8> {
        let mut data = Vec::new();
        for y in 0..2u8 {
            for x in 0..3u8 {
                data.extend_from_slice(&[x, y, 0, 255]);
            }
        }
        data
    }

    #[test]
    fn quarter_turns_move_corners_where_expected() {
        let src = coordinates_picture();
        let mut out = Vec::new();
        let (w, h) = rotate_quarter(&src, 3, 2, Rotation::Cw90, &mut out);
        assert_eq!((w, h), (2, 3));
        // Turning clockwise puts the old bottom left corner at the top left.
        assert_eq!(&out[0..2], &[0, 1]);
        // And the old top left at the top right.
        assert_eq!(&out[4..6], &[0, 0]);

        let (w, h) = rotate_quarter(&src, 3, 2, Rotation::Cw180, &mut out);
        assert_eq!((w, h), (3, 2));
        assert_eq!(&out[0..2], &[2, 1]);

        let (w, h) = rotate_quarter(&src, 3, 2, Rotation::Cw270, &mut out);
        assert_eq!((w, h), (2, 3));
        // Anticlockwise puts the old top right corner at the top left.
        assert_eq!(&out[0..2], &[2, 0]);
    }

    fn solid(width: u32, height: u32) -> Vec<u8> {
        [200u8, 100, 50, 255].repeat((width * height) as usize)
    }

    #[test]
    fn compose_without_turning_copies_the_picture() {
        let layout = Composition {
            box_width: 8.0,
            box_height: 4.0,
            image: RectF { x: 0.0, y: 0.0, width: 8.0, height: 4.0 },
            radius: 0.0,
            degrees: 0.0,
        };
        let mut out = Vec::new();
        let size = compose(&solid(8, 4), 8, 4, &layout, &mut out);
        assert_eq!(size, (8, 4));
        assert!(out.as_chunks::<4>().0.iter().all(|pixel| *pixel == [200, 100, 50, 255]));
    }

    #[test]
    fn compose_turned_a_quarter_swaps_the_bounds() {
        let layout = Composition {
            box_width: 8.0,
            box_height: 4.0,
            image: RectF { x: 0.0, y: 0.0, width: 8.0, height: 4.0 },
            radius: 0.0,
            degrees: 90.0,
        };
        let mut out = Vec::new();
        let size = compose(&solid(8, 4), 8, 4, &layout, &mut out);
        assert_eq!(size, (4, 8));
        let opaque = out.as_chunks::<4>().0.iter().filter(|pixel| pixel[3] == 255).count();
        assert!(opaque >= 28, "{opaque} of 32 pixels opaque");
    }

    #[test]
    fn compose_at_forty_five_degrees_leaves_corners_clear() {
        let layout = Composition {
            box_width: 20.0,
            box_height: 20.0,
            image: RectF { x: 0.0, y: 0.0, width: 20.0, height: 20.0 },
            radius: 0.0,
            degrees: 45.0,
        };
        let mut out = Vec::new();
        let (w, h) = compose(&solid(20, 20), 20, 20, &layout, &mut out);
        assert_eq!((w, h), (29, 29));
        // The bounding box's corner is outside the diamond.
        assert_eq!(out[3], 0);
        // Its centre is inside.
        let centre = ((h / 2 * w + w / 2) * 4) as usize;
        assert_eq!(&out[centre..centre + 4], &[200, 100, 50, 255]);
    }

    #[test]
    fn compose_rounds_corners_and_letterboxes() {
        let layout = Composition {
            box_width: 20.0,
            box_height: 20.0,
            image: RectF { x: 0.0, y: 5.0, width: 20.0, height: 10.0 },
            radius: 6.0,
            degrees: 0.0,
        };
        let mut out = Vec::new();
        compose(&solid(20, 10), 20, 10, &layout, &mut out);
        let alpha = |x: usize, y: usize| out[(y * 20 + x) * 4 + 3];
        // Above the picture is letterbox, so clear.
        assert_eq!(alpha(10, 1), 0);
        // The middle of the picture is solid.
        assert_eq!(alpha(10, 10), 255);
        let rounded = Composition { image: RectF { x: 0.0, y: 0.0, width: 20.0, height: 20.0 }, ..layout };
        compose(&solid(20, 20), 20, 20, &rounded, &mut out);
        // The very corner is cut away by the radius.
        assert_eq!(out[3], 0);
    }
}
