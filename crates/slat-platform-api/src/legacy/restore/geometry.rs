use crate::legacy::layout::calculate_offscreen_rect;
use crate::legacy::owner_display_for_any;
use crate::legacy::{DisplayInfo, Rect, Size, SpaceId};
use slat_core::OffscreenCorner;

const EDGE_SLOP: f64 = 5.0;

pub fn centered(size: Size, bounds: Rect) -> Rect {
    Rect::new(
        bounds.origin.x + bounds.size.width / 2.0 - size.width / 2.0,
        bounds.origin.y + bounds.size.height / 2.0 - size.height / 2.0,
        size.width,
        size.height,
    )
}

/// A window is offscreen only when it is outside every display. The single
/// display test deliberately keeps the historical right/bottom/left slop and
/// does not reject windows above the menu bar.
pub fn is_offscreen(frame: Rect, screens: &[Rect]) -> bool {
    screens.iter().all(|screen| is_outside(frame, *screen))
}

fn is_outside(frame: Rect, screen: Rect) -> bool {
    frame.origin.x >= screen.origin.x + screen.size.width - EDGE_SLOP
        || frame.origin.y >= screen.origin.y + screen.size.height - EDGE_SLOP
        || frame.origin.x + frame.size.width <= screen.origin.x + EDGE_SLOP
}

/// Where a parked window has to be written after a display topology change.
///
/// The park frames come from `calculate_offscreen_rect`, i.e. the edge of the
/// display that owned the window's Space at park time. Once that display is
/// gone, those frames sit outside every remaining display (Spec §5.2). This is
/// the one place the hot-plug path may write geometry, and it only ever
/// re-anchors a window this engine parked itself.
///
/// `None` means the window needs no write: its parked frame still lies outside
/// at least one current display, or there is no display to anchor to.
///
/// The target display is the one that owns the window's Space when that
/// display is still in the current inventory (ADR-0035); otherwise the active
/// display, because the owner — and the Space with it — is on the display that
/// just disappeared. The frame keeps its size and only moves to that display's
/// offscreen corner: the parked frame is never user-visible, so no content is
/// lost, and rewriting its *size* would corrupt the restore back to a real
/// frame.
pub fn reanchored_park_frame(
    parked: Rect,
    displays: &[DisplayInfo],
    spaces: &[SpaceId],
    corner: OffscreenCorner,
) -> Option<Rect> {
    let screens = displays
        .iter()
        .map(|display| display.visible_frame)
        .collect::<Vec<_>>();
    if screens.is_empty() || !is_offscreen(parked, &screens) {
        return None;
    }
    let display = owner_display_for_any(displays, spaces)
        .or_else(|| displays.iter().find(|display| display.is_active))
        .or_else(|| displays.first())?;
    let frame = calculate_offscreen_rect(parked.size, display.visible_frame, corner);
    (frame != parked).then_some(frame)
}

/// Restore success follows the user-visible outcome, not equality to the
/// requested frame: a system-clamped size is acceptable as long as the whole
/// window fits inside one display's visible area.
pub fn frame_is_visible(frame: Rect, screens: &[Rect]) -> bool {
    screens.iter().any(|screen| {
        frame.origin.x >= screen.origin.x
            && frame.origin.y >= screen.origin.y
            && frame.origin.x + frame.size.width <= screen.origin.x + screen.size.width
            && frame.origin.y + frame.size.height <= screen.origin.y + screen.size.height
    })
}
