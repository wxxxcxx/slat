//! The visible face a covered Maximize target currently occupies.

use super::super::effect::LayoutEffect;
use crate::legacy::{LogicalWindowId, Rect, StandInPresenter};

/// The visible face a covered Maximize target currently occupies: the
/// remembered proxy rect, else the cover window's own frame. `None` means the
/// record holds only a park (no cover was ever presented at a known rect), so
/// the ordinary placement write is the whole episode.
pub(super) fn cover_visible_frame(
    last_applied: Option<LayoutEffect>,
    window_id: LogicalWindowId,
    standins: &dyn StandInPresenter,
) -> Option<Rect> {
    match last_applied {
        Some(LayoutEffect::SnapshotProxy { proxy_rect, .. }) => Some(proxy_rect),
        _ => standins.stand_in_window_frame(window_id),
    }
}
