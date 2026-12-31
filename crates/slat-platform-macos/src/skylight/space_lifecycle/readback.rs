use super::super::api::managed_display_spaces;
use slat_platform_api::legacy::{DisplayId, SpaceId};

/// The live Space strip of one display, in strip order.
pub(super) fn display_spaces(display_id: &DisplayId) -> Option<Vec<SpaceId>> {
    let displays = managed_display_spaces().ok()?;
    let display = displays
        .into_iter()
        .find(|display| &display.display_id == display_id)?;
    Some(display.spaces.into_iter().map(|(id, _)| id).collect())
}

/// A Space present after the mutation that was absent before it.
pub(super) fn new_space_id(before: &[SpaceId], after: &[SpaceId]) -> Option<SpaceId> {
    after.iter().copied().find(|space| !before.contains(space))
}

/// Whether `space_id` now sits at the requested 0-based position.
pub(super) fn move_landed(after: &[SpaceId], space_id: SpaceId, target_index: usize) -> bool {
    after.get(target_index) == Some(&space_id)
}

/// Whether `space_id` disappeared from the strip.
pub(super) fn destroy_landed(after: &[SpaceId], space_id: SpaceId) -> bool {
    !after.contains(&space_id)
}

/// Order Mission Control's list buttons left to right by their x positions,
/// returning indices into the input slice.
pub(super) fn order_by_x(xs: &[f64]) -> Vec<usize> {
    let mut order = (0..xs.len()).collect::<Vec<_>>();
    order.sort_by(|left, right| xs[*left].total_cmp(&xs[*right]));
    order
}
