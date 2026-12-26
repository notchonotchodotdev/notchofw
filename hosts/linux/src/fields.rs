//! A text field on Linux draws its own text (a native entry, for IME and the caret) over the field
//! the painting draws, so the painting's text there is left out.

use notcho_hostkit::geometry::Rect;

/// Whether `rect` lies inside one of `fields`.
pub fn covered(rect: Rect, fields: &[Rect]) -> bool {
    fields.iter().any(|f| {
        rect.x >= f.x && rect.y >= f.y && rect.max_x() <= f.max_x() && rect.max_y() <= f.max_y()
    })
}
