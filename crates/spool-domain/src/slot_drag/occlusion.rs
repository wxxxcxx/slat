use crate::Rect;

/// The sub-rectangles of `hit_rect` that no window in `occluders_front_to_back`
/// covers (ADR-0043 §2).
///
/// `occluders_front_to_back` lists window rects in the WindowServer's
/// front-to-back stacking order — the order
/// [`WindowReading::window_hit_test_order`](crate::WindowReading::window_hit_test_order)
/// reports, with each window's `cg_bounds` as the rect. Both the hit rect and
/// the occluders live in the same CoreGraphics global coordinate space; the
/// function itself is unit-agnostic. An occluder only matters where it
/// overlaps the hit rect, so callers may pass whatever superset is cheap to
/// enumerate.
///
/// The result is the set of visible pixels: a pointer in any returned rect
/// sees the hit rect's content, a pointer outside all of them does not. An
/// empty result is a first-class answer — the hit rect is fully covered, so
/// whatever it names is currently unreachable (correctly hidden, not an
/// error).
///
/// Order within the result is unspecified; treat it as a set.
pub fn visible_rect_difference(hit_rect: Rect, occluders_front_to_back: &[Rect]) -> Vec<Rect> {
    if !rect_is_usable(hit_rect) {
        return Vec::new();
    }
    let mut remaining = vec![hit_rect];
    for occluder in occluders_front_to_back {
        if !rect_is_usable(*occluder) {
            continue;
        }
        let mut next = Vec::new();
        for rect in &remaining {
            next.extend(subtract_rect(*rect, *occluder));
        }
        remaining = next;
        if remaining.is_empty() {
            break;
        }
    }
    remaining
}

fn rect_is_usable(rect: Rect) -> bool {
    rect.origin.x.is_finite()
        && rect.origin.y.is_finite()
        && rect.size.width.is_finite()
        && rect.size.height.is_finite()
        && rect.size.width > 0.0
        && rect.size.height > 0.0
}

/// `rect` minus `cut`: zero pieces when `cut` covers it, one when they are
/// disjoint, up to four strips otherwise. Touching edges subtract nothing.
fn subtract_rect(rect: Rect, cut: Rect) -> Vec<Rect> {
    let cut_right = cut.origin.x + cut.size.width;
    let cut_bottom = cut.origin.y + cut.size.height;
    let rect_right = rect.origin.x + rect.size.width;
    let rect_bottom = rect.origin.y + rect.size.height;
    if cut_right <= rect.origin.x
        || cut.origin.x >= rect_right
        || cut_bottom <= rect.origin.y
        || cut.origin.y >= rect_bottom
    {
        return vec![rect];
    }
    let inside_left = cut.origin.x.max(rect.origin.x);
    let inside_top = cut.origin.y.max(rect.origin.y);
    let inside_right = cut_right.min(rect_right);
    let inside_bottom = cut_bottom.min(rect_bottom);
    let mut pieces = Vec::with_capacity(4);
    if inside_left > rect.origin.x {
        pieces.push(Rect::new(
            rect.origin.x,
            rect.origin.y,
            inside_left - rect.origin.x,
            rect.size.height,
        ));
    }
    if rect_right > inside_right {
        pieces.push(Rect::new(
            inside_right,
            rect.origin.y,
            rect_right - inside_right,
            rect.size.height,
        ));
    }
    if inside_top > rect.origin.y {
        pieces.push(Rect::new(
            inside_left,
            rect.origin.y,
            inside_right - inside_left,
            inside_top - rect.origin.y,
        ));
    }
    if rect_bottom > inside_bottom {
        pieces.push(Rect::new(
            inside_left,
            inside_bottom,
            inside_right - inside_left,
            rect_bottom - inside_bottom,
        ));
    }
    pieces
}
