//! The AX frame-write protocol, split from the writer so each axis shape is
//! readable on its own.

use slat_platform_api::legacy::{Rect, WindowWriteError, WriteAxes};

/// Which arrangement of a whole-frame write the caller wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameOrder {
    /// `size → position → size`: the placement order.
    Placement,
    /// `position → size`: the park order (Item #164).
    Park,
}

/// Writes one whole frame in the order `order` asks for; single-axis shapes
/// are the same in both orders.
///
/// [`WriteAxes::Full`] in [`FrameOrder::Placement`] is `size → position →
/// size`. A placement must never reorder it to a bare `position → size`
/// (Item #164's park arm is the one deliberate exception): macOS clamps every
/// `AXSize` write to what fits on the display the window is currently on, so a
/// size written only after the move is clamped against the *old* display; the
/// window would land on the new display with a truncated frame. Writing the
/// size first, moving, and writing the same size again gives the window its
/// full size on the display it now occupies. yabai, AeroSpace, Silica,
/// Hammerspoon and Rectangle all use this order for exactly this reason
/// (`.scratch/wm-research/window-management-comparison.md` §3.1).
///
/// The single-axis shapes exist because macOS drops one of two
/// `AXSize`→`AXPosition` writes issued back to back: a write that changes only
/// one axis must not pay for the other axis's system call.
pub(crate) fn run_protocol(
    frame: Rect,
    axes: WriteAxes,
    order: FrameOrder,
    write_size: impl FnMut(slat_platform_api::legacy::Size) -> Result<(), WindowWriteError>,
    write_position: impl FnMut(slat_platform_api::legacy::Point) -> Result<(), WindowWriteError>,
) -> Result<(), WindowWriteError> {
    let (mut write_size, mut write_position) = (write_size, write_position);
    match (axes, order) {
        // The park arm moves the window off the visible area first and only
        // then gives it the landing size there (Item #164). A park's own size
        // write is a resize: macOS pulls a resized off-screen window back on
        // screen, so writing the size first is exactly the visible shrink the
        // owner reported at the old origin. The park endpoint is off screen by
        // construction, so the move can go first; the placement leg that
        // follows still pays `size → position → size`.
        (WriteAxes::Full, FrameOrder::Park) => {
            write_position(frame.origin)?;
            write_size(frame.size)
        }
        (WriteAxes::Full, FrameOrder::Placement) => {
            write_size(frame.size)?;
            write_position(frame.origin)?;
            write_size(frame.size)
        }
        (WriteAxes::PositionOnly, _) => write_position(frame.origin),
        (WriteAxes::SizeOnly, _) => write_size(frame.size),
    }
}

/// How many corrective writes one landed frame may still cost.
///
/// A frame the application accepted can still be clamped (a size the window
/// does not allow, a position macOS pulls back on screen). The correction is
/// bounded: two more writes, then the divergence is reported once and the
/// existing settle path owns the window.
pub(crate) const LANDING_VERIFY_ATTEMPTS: u8 = 2;

/// The axes of `target` the live frame `observed` still misses, narrowed to
/// the axes the intent asked to change; `None` when the written axes agree.
///
/// The tolerances are the engine's own (`ORIGIN_TOLERANCE` /
/// `SIZE_TOLERANCE`), so "landed" means the same thing here as in the layout
/// pass's judgement.
pub(crate) fn deviating_axes(target: Rect, observed: Rect, axes: WriteAxes) -> Option<WriteAxes> {
    let origin_off = !matches!(axes, WriteAxes::SizeOnly)
        && ((target.origin.x - observed.origin.x).abs()
            > slat_platform_api::legacy::ORIGIN_TOLERANCE
            || (target.origin.y - observed.origin.y).abs()
                > slat_platform_api::legacy::ORIGIN_TOLERANCE);
    let size_off = !matches!(axes, WriteAxes::PositionOnly)
        && ((target.size.width - observed.size.width).abs()
            > slat_platform_api::legacy::SIZE_TOLERANCE
            || (target.size.height - observed.size.height).abs()
                > slat_platform_api::legacy::SIZE_TOLERANCE);
    match (origin_off, size_off) {
        (true, true) => Some(WriteAxes::Full),
        (true, false) => Some(WriteAxes::PositionOnly),
        (false, true) => Some(WriteAxes::SizeOnly),
        (false, false) => None,
    }
}

/// Read the landed frame back and rewrite the axes that missed, at most
/// [`LANDING_VERIFY_ATTEMPTS`] times.
///
/// Returns `Some((observed, attempts))` when the window still deviates
/// afterwards, so the caller can report it; `None` when it agrees or when the
/// frame cannot be read (an unreadable frame is a missing fact, not a landing
/// miss, and the settle path judges it later).
pub(crate) fn verify_landing(
    target: Rect,
    axes: WriteAxes,
    mut read: impl FnMut() -> Option<Rect>,
    mut rewrite: impl FnMut(WriteAxes) -> Result<(), WindowWriteError>,
) -> Option<(Rect, u8)> {
    let mut attempts = 0u8;
    loop {
        let observed = read()?;
        let deviating = deviating_axes(target, observed, axes)?;
        if attempts >= LANDING_VERIFY_ATTEMPTS {
            return Some((observed, attempts));
        }
        attempts += 1;
        if rewrite(deviating).is_err() {
            return Some((observed, attempts));
        }
    }
}

/// Test scaffolding shared by this module's axis tests and the writer's
/// full-protocol tests, so the recorded step shape has one definition.
#[cfg(test)]
pub(crate) mod test_support {
    use super::{FrameOrder, run_protocol};
    use slat_platform_api::legacy::{Point, Rect, Size, WindowWriteError, WriteAxes};
    use std::cell::RefCell;

    /// One frame-write step, named so tests can assert the protocol order.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub(crate) enum FrameWrite {
        Position(Point),
        Size(Size),
    }

    /// Records every step the protocol issues, optionally failing the write at
    /// `fail_at` (zero-based) to lock the error semantics.
    pub(crate) fn record(
        frame: Rect,
        axes: WriteAxes,
        fail_at: Option<usize>,
    ) -> (Vec<FrameWrite>, Result<(), WindowWriteError>) {
        record_in(frame, axes, FrameOrder::Placement, fail_at)
    }

    /// [`record`] in the park order: the arm that moves the window off screen
    /// before it resizes it (Item #164).
    pub(crate) fn record_park(
        frame: Rect,
        fail_at: Option<usize>,
    ) -> (Vec<FrameWrite>, Result<(), WindowWriteError>) {
        record_in(frame, WriteAxes::Full, FrameOrder::Park, fail_at)
    }

    fn record_in(
        frame: Rect,
        axes: WriteAxes,
        order: FrameOrder,
        fail_at: Option<usize>,
    ) -> (Vec<FrameWrite>, Result<(), WindowWriteError>) {
        let writes = RefCell::new(Vec::new());
        let write = |step: FrameWrite| {
            let mut writes = writes.borrow_mut();
            let index = writes.len();
            writes.push(step);
            if fail_at == Some(index) {
                Err(WindowWriteError::AccessibilityDenied)
            } else {
                Ok(())
            }
        };
        let result = run_protocol(
            frame,
            axes,
            order,
            |size| write(FrameWrite::Size(size)),
            |origin| write(FrameWrite::Position(origin)),
        );
        (writes.into_inner(), result)
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{FrameWrite, record, record_park};
    use slat_platform_api::legacy::{Rect, WriteAxes};

    /// Item #164: the park arm moves the window off the visible area first and
    /// only resizes it there. The reverse arm is the visible shrink the owner
    /// reported: macOS pulls a resized off-screen window back on screen, so a
    /// size written before the move lands at the window's old origin.
    #[test]
    fn a_park_moves_the_window_off_screen_before_it_resizes_it() {
        let frame = Rect::new(1_000.0, 800.0, 900.0, 600.0);
        let (writes, result) = record_park(frame, None);

        assert!(result.is_ok());
        assert_eq!(
            writes,
            vec![
                FrameWrite::Position(frame.origin),
                FrameWrite::Size(frame.size),
            ],
            "the park order is position → size, never size → position → size"
        );
    }

    #[test]
    fn position_only_writes_only_position() {
        let frame = Rect::new(120.0, 80.0, 900.0, 600.0);
        let (writes, result) = record(frame, WriteAxes::PositionOnly, None);

        assert!(result.is_ok());
        assert_eq!(
            writes,
            vec![FrameWrite::Position(frame.origin)],
            "a position-only write issues no AXSize write at all"
        );
    }

    /// A landed frame that agrees within the engine's tolerances owes no
    /// second write: the readback is a judgement, not a repair loop.
    #[test]
    fn an_agreeing_landing_is_not_rewritten() {
        let target = Rect::new(100.0, 50.0, 800.0, 600.0);
        let reads = std::cell::Cell::new(0usize);
        let rewrites = std::cell::RefCell::new(Vec::new());
        let outcome = super::verify_landing(
            target,
            WriteAxes::Full,
            || {
                reads.set(reads.get() + 1);
                Some(target)
            },
            |axes| {
                rewrites.borrow_mut().push(axes);
                Ok(())
            },
        );
        assert!(outcome.is_none());
        assert_eq!(reads.get(), 1, "one readback decides a landed frame");
        assert!(
            rewrites.borrow().is_empty(),
            "an agreeing frame is never rewritten"
        );
    }

    /// A frame the application clamped is corrected on the axes that missing
    /// only, and the correction stops as soon as the frame agrees.
    #[test]
    fn a_deviating_landing_is_corrected_on_its_axis_and_then_stops() {
        let target = Rect::new(100.0, 50.0, 800.0, 600.0);
        let observed = std::cell::Cell::new(Rect::new(100.0, 50.0, 640.0, 600.0));
        let rewrites = std::cell::RefCell::new(Vec::new());
        let outcome = super::verify_landing(
            target,
            WriteAxes::Full,
            || Some(observed.get()),
            |axes| {
                rewrites.borrow_mut().push(axes);
                observed.set(target);
                Ok(())
            },
        );
        assert!(outcome.is_none());
        assert_eq!(
            rewrites.borrow().clone(),
            vec![WriteAxes::SizeOnly],
            "only the axis that missed is written again"
        );
    }

    /// A window that never lands is corrected exactly the bounded number of
    /// times and reported, never retried into the next frame.
    #[test]
    fn a_frame_that_never_lands_is_corrected_the_bounded_number_of_times() {
        let target = Rect::new(100.0, 50.0, 800.0, 600.0);
        let observed = Rect::new(100.0, 50.0, 640.0, 600.0);
        let rewrites = std::cell::RefCell::new(Vec::new());
        let outcome = super::verify_landing(
            target,
            WriteAxes::SizeOnly,
            || Some(observed),
            |axes| {
                rewrites.borrow_mut().push(axes);
                Ok(())
            },
        );
        let (last, attempts) = outcome.expect("a permanent deviation is reported");
        assert_eq!(last, observed);
        assert_eq!(attempts, super::LANDING_VERIFY_ATTEMPTS);
        assert_eq!(
            rewrites.borrow().len(),
            usize::from(super::LANDING_VERIFY_ATTEMPTS)
        );
    }

    /// A position-only intent never judges the size axis it did not write.
    #[test]
    fn a_narrowed_intent_judges_only_the_axes_it_wrote() {
        let target = Rect::new(100.0, 50.0, 800.0, 600.0);
        let observed = Rect::new(100.0, 50.0, 640.0, 600.0);
        let outcome = super::verify_landing(
            target,
            WriteAxes::PositionOnly,
            || Some(observed),
            |_| Ok(()),
        );
        assert!(
            outcome.is_none(),
            "the size the intent never wrote cannot be a deviation"
        );
    }

    /// An unreadable frame is a missing fact, not a miss: nothing is rewritten
    /// and the settle path judges the window later.
    #[test]
    fn an_unreadable_landing_is_not_a_deviation() {
        let target = Rect::new(100.0, 50.0, 800.0, 600.0);
        let rewrites = std::cell::RefCell::new(Vec::new());
        let outcome = super::verify_landing(
            target,
            WriteAxes::Full,
            || None,
            |axes| {
                rewrites.borrow_mut().push(axes);
                Ok(())
            },
        );
        assert!(outcome.is_none());
        assert!(rewrites.borrow().is_empty());
    }

    #[test]
    fn size_only_writes_only_size() {
        let frame = Rect::new(120.0, 80.0, 900.0, 600.0);
        let (writes, result) = record(frame, WriteAxes::SizeOnly, None);

        assert!(result.is_ok());
        assert_eq!(
            writes,
            vec![FrameWrite::Size(frame.size)],
            "a size-only write issues no AXPosition write at all"
        );
    }
}
