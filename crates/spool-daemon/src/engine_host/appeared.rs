use super::*;

/// A newly launched application animates its first window into place. The
/// appeared fast path can win that race by writing the tiled frame while the
/// opening animation is still running, and AppKit then restores the window's
/// default frame without posting another AX notification. Re-assert the same
/// target once the animation must be over instead of leaving the window on its
/// default frame until the next unrelated event.
pub(super) const APPEARED_WRITE_CONFIRM_DELAY: Duration = Duration::from_millis(250);
pub(super) const APPEARED_WRITE_CONFIRM_ATTEMPTS: u8 = 2;
/// AppKit/AX may round or clamp a written frame by a few points. Only a frame
/// that is clearly the application's default counts as a lost write.
const APPEARED_WRITE_CONFIRM_TOLERANCE: f64 = 8.0;

#[derive(Clone, Copy)]
pub(super) struct AppearedWriteConfirmation {
    pub(super) pid: ProcessId,
    pub(super) space: SpaceId,
    pub(super) target: Rect,
    /// The fast-path write was a Cover park, not a Place.
    pub(super) is_park: bool,
    pub(super) due: Instant,
    pub(super) remaining: u8,
}

pub(super) fn frames_close(lhs: Rect, rhs: Rect) -> bool {
    (lhs.origin.x - rhs.origin.x).abs() <= APPEARED_WRITE_CONFIRM_TOLERANCE
        && (lhs.origin.y - rhs.origin.y).abs() <= APPEARED_WRITE_CONFIRM_TOLERANCE
        && (lhs.size.width - rhs.size.width).abs() <= APPEARED_WRITE_CONFIRM_TOLERANCE
        && (lhs.size.height - rhs.size.height).abs() <= APPEARED_WRITE_CONFIRM_TOLERANCE
}
