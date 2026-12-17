//! Long lists that draw only the rows in view.

use std::ops::Range;

use gpui::{App, ElementId, IntoElement, UniformList, Window, uniform_list};

/// A virtualised list of `count` rows, each built by `row`.
///
/// `uniform_list` measures the first row and assumes the rest are the same
/// height, then asks only for the rows in view, so a hundred and fifty
/// thousand rows cost what thirty do. Give it a height (it fills its parent
/// otherwise) and, to scroll it from code or read where it is, a
/// `UniformListScrollHandle` with `.track_scroll(&handle)`.
pub fn virtual_rows<E: IntoElement>(
    id: impl Into<ElementId>,
    count: usize,
    row: impl Fn(usize, &mut Window, &mut App) -> E + 'static,
) -> UniformList {
    uniform_list(id, count, move |range: Range<usize>, window, cx| {
        range.map(|index| row(index, window, cx)).collect::<Vec<_>>()
    })
}
