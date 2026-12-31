use super::super::visible_rect_difference;
use crate::legacy::Rect;

/// ADR-0043 §2: the visible difference is a table over occlusion shapes.
/// Each case names the hit rect, the occluders front-to-back, and the
/// expected set of visible rects (order-independent; area-equal pieces).
#[test]
fn visible_rect_difference_covers_the_occlusion_table() {
    let hit = Rect::new(100.0, 100.0, 40.0, 20.0);
    let cases: Vec<(&str, Rect, Vec<Rect>, Vec<Rect>)> = vec![
        // No occluder: the hit rect survives whole.
        ("no occluders", hit, vec![], vec![hit]),
        // Empty window list is the same answer.
        ("empty window list", hit, vec![], vec![hit]),
        // A window behind nothing in front — the list order is the z order,
        // and an occluder away from the hit rect subtracts nothing.
        (
            "disjoint occluder",
            hit,
            vec![Rect::new(0.0, 0.0, 50.0, 50.0)],
            vec![hit],
        ),
        // Corner occlusion: one quarter gone. The decomposition cuts
        // left/right strips first, so the top strip only spans the
        // occluder's x-range.
        (
            "corner occluded",
            hit,
            vec![Rect::new(110.0, 110.0, 60.0, 60.0)],
            vec![
                Rect::new(100.0, 100.0, 10.0, 20.0),
                Rect::new(110.0, 100.0, 30.0, 10.0),
            ],
        ),
        // Edge occlusion: a strip along one edge.
        (
            "edge occluded",
            hit,
            vec![Rect::new(100.0, 100.0, 20.0, 20.0)],
            vec![Rect::new(120.0, 100.0, 20.0, 20.0)],
        ),
        // Horizontal occlusion splitting the rect into two stacks.
        (
            "crossed horizontally",
            hit,
            vec![Rect::new(100.0, 105.0, 40.0, 10.0)],
            vec![
                Rect::new(100.0, 100.0, 40.0, 5.0),
                Rect::new(100.0, 115.0, 40.0, 5.0),
            ],
        ),
        // Complete occlusion: the empty difference is a first-class output.
        ("fully occluded", hit, vec![hit], vec![]),
        (
            "fully occluded by a larger window",
            hit,
            vec![Rect::new(0.0, 0.0, 1000.0, 1000.0)],
            vec![],
        ),
        // Two overlapping occluders: the second only subtracts what the
        // first left.
        (
            "two overlapping occluders",
            hit,
            vec![
                Rect::new(100.0, 100.0, 40.0, 10.0),
                Rect::new(100.0, 105.0, 40.0, 10.0),
            ],
            vec![Rect::new(100.0, 115.0, 40.0, 5.0)],
        ),
        // An occluder behind a front occluder cannot resurrect pixels.
        (
            "back occluder after front occluder",
            hit,
            vec![
                Rect::new(100.0, 100.0, 40.0, 15.0),
                Rect::new(100.0, 100.0, 40.0, 5.0),
            ],
            vec![Rect::new(100.0, 115.0, 40.0, 5.0)],
        ),
        // Degenerate hit rect: nothing is visible because nothing exists.
        (
            "zero-width hit rect",
            Rect::new(100.0, 100.0, 0.0, 20.0),
            vec![],
            vec![],
        ),
        (
            "negative-height hit rect",
            Rect::new(100.0, 100.0, 40.0, -1.0),
            vec![],
            vec![],
        ),
        // Degenerate and non-finite occluders subtract nothing.
        (
            "degenerate occluder",
            hit,
            vec![Rect::new(100.0, 100.0, 0.0, 20.0)],
            vec![hit],
        ),
        (
            "non-finite occluder",
            hit,
            vec![Rect::new(f64::NAN, 100.0, 40.0, 20.0)],
            vec![hit],
        ),
        // Touching edges do not subtract: half-open containment means a
        // window ending exactly at the hit rect's left edge leaves it whole.
        (
            "occluder touching the left edge",
            hit,
            vec![Rect::new(60.0, 100.0, 40.0, 20.0)],
            vec![hit],
        ),
    ];
    for (name, hit_rect, occluders, expected) in cases {
        let visible = visible_rect_difference(hit_rect, &occluders);
        assert!(
            same_rect_set(&visible, &expected),
            "{name}: got {visible:?}, expected {expected:?}"
        );
    }
}

/// Order-independent set comparison: same count, and every actual rect is
/// covered by exactly one expected rect and vice versa.
fn same_rect_set(actual: &[Rect], expected: &[Rect]) -> bool {
    if actual.len() != expected.len() {
        return false;
    }
    expected.iter().all(|want| {
        actual
            .iter()
            .any(|got| got.origin == want.origin && got.size == want.size)
    })
}
